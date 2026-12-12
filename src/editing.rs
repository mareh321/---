use crate::parse::{
    elements, eval_operand, identifier, kind, matrix_cells, named, Xml, COLUMN_MAJOR_MATRIX, ML,
};
use crate::value::Calc;
use roxmltree::{Document, ParsingOptions};
use std::io::Write;
use std::ops::Range;
use std::path::Path;

const WS: &str = "http://schemas.mathsoft.com/worksheet30";
const MAX_FORMULA_BYTES: usize = 16_384;
const TABLE_HEADER_COMMENT: &str = "list-table-headers:";

fn matrix_order_comment() -> String {
    format!("<!--{COLUMN_MAJOR_MATRIX}-->")
}

fn column_major_indices(rows: usize, cols: usize) -> impl Iterator<Item = usize> {
    (0..cols).flat_map(move |column| (0..rows).map(move |row| row * cols + column))
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Token<'a> {
    Number(&'a str, bool),
    Text(&'a str),
    Id(&'a str),
    Op(&'static str),
    Mark(char),
    Assign,
    GlobalAssign,
    LocalAssign,
    SymEval,
    End,
}

fn tokenize(mut rest: &str) -> Calc<Vec<Token<'_>>> {
    let mut tokens = Vec::new();
    while !rest.is_empty() {
        let first = rest.chars().next().expect("nonempty");
        if first.is_whitespace() {
            rest = &rest[first.len_utf8()..];
            continue;
        }
        let (token, length) = if first.is_ascii_digit()
            || (first == '.' && rest.as_bytes().get(1).is_some_and(u8::is_ascii_digit))
        {
            let bytes = rest.as_bytes();
            let mut i = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
            if bytes.get(i) == Some(&b'.') && bytes.get(i + 1) != Some(&b'.') {
                i += 1;
                i += bytes[i..].iter().take_while(|b| b.is_ascii_digit()).count();
            }
            if matches!(bytes.get(i), Some(b'e' | b'E')) {
                i += 1;
                if matches!(bytes.get(i), Some(b'-' | b'+')) {
                    i += 1;
                }
                let exponent = bytes[i..].iter().take_while(|b| b.is_ascii_digit()).count();
                if exponent == 0 {
                    return Err("после e требуется показатель степени".into());
                }
                i += exponent;
            }
            let imaginary = bytes.get(i) == Some(&b'i')
                && !rest[i + 1..]
                    .chars()
                    .next()
                    .is_some_and(identifier_character);
            let literal = &rest[..i];
            if !literal.parse::<f64>().is_ok_and(f64::is_finite) {
                return Err("неверное число".into());
            }
            (
                Token::Number(literal, imaginary),
                i + usize::from(imaginary),
            )
        } else if first == '"' {
            let mut end = 1;
            loop {
                end += rest[end..].find('"').ok_or("незакрытая строка в формуле")?;
                if rest.as_bytes().get(end + 1) != Some(&b'"') {
                    break;
                }
                end += 2;
            }
            (Token::Text(&rest[1..end]), end + 1)
        } else if first.is_alphabetic() || matches!(first, '_' | '°' | '∞') {
            let length = rest
                .char_indices()
                .skip(1)
                .take_while(|&(i, c)| identifier_character(c) && !rest[i..].starts_with(".."))
                .last()
                .map_or(first.len_utf8(), |(i, c)| i + c.len_utf8());
            (Token::Id(&rest[..length]), length)
        } else if rest.starts_with("===") {
            (Token::GlobalAssign, 3)
        } else if let Some((_, token)) = [
            (":=", Token::Assign),
            ("<-", Token::LocalAssign),
            ("->", Token::SymEval),
            ("..", Token::Op("range")),
            ("==", Token::Op("equal")),
            ("!=", Token::Op("notEqual")),
            ("<=", Token::Op("lessOrEqual")),
            (">=", Token::Op("greaterOrEqual")),
        ]
        .into_iter()
        .find(|(text, _)| rest.starts_with(text))
        {
            (token, 2)
        } else {
            let token = match first {
                '+' => Token::Op("plus"),
                ':' => Token::Assign,
                '≡' => Token::GlobalAssign,
                '←' => Token::LocalAssign,
                '→' => Token::SymEval,
                '-' | '−' => Token::Op("minus"),
                '*' | '·' | '×' => Token::Op("mult"),
                '/' | '÷' => Token::Op("div"),
                '^' => Token::Op("pow"),
                '<' => Token::Op("lessThan"),
                '>' => Token::Op("greaterThan"),
                '≠' => Token::Op("notEqual"),
                '≤' => Token::Op("lessOrEqual"),
                '≥' => Token::Op("greaterOrEqual"),
                '(' | ')' | '[' | ']' | ',' | ';' | '=' => Token::Mark(first),
                _ => return Err(format!("неожиданный символ «{first}»")),
            };
            (token, first.len_utf8())
        };
        rest = &rest[length..];
        tokens.push(token);
        if tokens.len() > 512 {
            return Err("формула слишком длинная".into());
        }
    }
    tokens.push(Token::End);
    Ok(tokens)
}

fn identifier_character(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '.' || c == '°'
}

enum Expression {
    Real(String),
    Text(String),
    Imaginary(String),
    Id(String),
    Parenthesized(Box<Expression>),
    Operation(&'static str, Vec<Expression>),
    Call(String, Vec<Expression>),
    Index(Box<Expression>, Vec<Expression>),
    Matrix(usize, usize, Vec<Expression>),
    Span(Vec<Expression>),
    LocalAssign(String, Box<Expression>),
    LocalIndexedAssign(String, Vec<Expression>, Box<Expression>),
    Program(Vec<Expression>),
}

// Region dimensions for literal matrices inserted without the graphical editor.
// The canvas uses roughly 18 points per numeric row at its normal zoom.
fn matrix_region_size(expression: &Expression) -> Option<(usize, usize)> {
    let Expression::Matrix(rows, cols, cells) = expression else {
        return None;
    };
    fn cell_chars(cell: &Expression) -> usize {
        match cell {
            Expression::Real(text) | Expression::Id(text) => text.chars().count(),
            Expression::Text(text) => {
                text.lines()
                    .map(|line| line.chars().count())
                    .max()
                    .unwrap_or(0)
                    .min(60)
                    + 2
            }
            Expression::Imaginary(text) => text.len() + 1,
            Expression::Operation(_, args) if args.len() == 1 => cell_chars(&args[0]) + 1,
            _ => 12,
        }
    }

    let mut widths = vec![12; *cols];
    for cells in cells.chunks(*cols) {
        for (width, cell) in widths.iter_mut().zip(cells) {
            *width = (*width).max(cell_chars(cell) * 8);
        }
    }
    Some((
        180 + widths.iter().sum::<usize>() + 10 * cols,
        12 + 19 * rows,
    ))
}

struct Parser<'a> {
    tokens: Vec<Token<'a>>,
    index: usize,
}

fn precedence(op: &str) -> u8 {
    match op {
        "range" => 1,
        "plus" | "minus" => 3,
        "mult" | "div" => 4,
        "pow" => 6,
        _ => 2,
    }
}

impl Parser<'_> {
    fn current(&self) -> Token<'_> {
        self.tokens[self.index]
    }

    fn take(&mut self) -> Token<'_> {
        let index = self.index;
        if self.tokens[index] != Token::End {
            self.index += 1;
        }
        self.tokens[index]
    }

    fn expect(&mut self, token: Token<'_>) -> Calc<()> {
        if self.take() == token {
            Ok(())
        } else {
            Err(format!("ожидалось {}", description(token)))
        }
    }

    fn stmt(&mut self, depth: usize) -> Calc<Expression> {
        let lhs = self.expr(0, depth)?;
        if self.current() == Token::LocalAssign {
            self.take();
            let rhs = self.stmt(depth + 1)?;
            return match lhs {
                Expression::Id(name) => Ok(Expression::LocalAssign(name, Box::new(rhs))),
                Expression::Index(base, indices) => {
                    let Expression::Id(name) = *base else {
                        return Err(
                            "слева от <- ожидается имя переменной или элемент массива".into()
                        );
                    };
                    Ok(Expression::LocalIndexedAssign(name, indices, Box::new(rhs)))
                }
                _ => {
                    Err("слева от <- ожидается имя локальной переменной или элемент массива".into())
                }
            };
        }
        Ok(lhs)
    }

    fn arguments(&mut self, close: char, depth: usize) -> Calc<Vec<Expression>> {
        if self.current() == Token::Mark(close) {
            self.take();
            return Ok(Vec::new());
        }
        let mut args = vec![self.stmt(depth + 1)?];
        while self.current() == Token::Mark(',') {
            self.take();
            args.push(self.stmt(depth + 1)?);
            if args.len() > 32 {
                return Err("слишком много аргументов".into());
            }
        }
        self.expect(Token::Mark(close))?;
        Ok(args)
    }

    fn matrix(&mut self, depth: usize) -> Calc<Expression> {
        let mut rows = 0;
        let mut cols = 0;
        let mut items = Vec::new();
        loop {
            let mut entries = 1;
            items.push(self.expr(0, depth + 1)?);
            while self.current() == Token::Mark(',') {
                self.take();
                items.push(self.expr(0, depth + 1)?);
                entries += 1;
            }
            if rows == 0 {
                cols = entries;
            }
            if cols != entries {
                return Err("в строках матрицы должно быть одинаковое число элементов".into());
            }
            rows += 1;
            if self.current() != Token::Mark(';') {
                break;
            }
            self.take();
        }
        self.expect(Token::Mark(']'))?;
        Ok(Expression::Matrix(rows, cols, items))
    }

    fn expr(&mut self, minimum: u8, depth: usize) -> Calc<Expression> {
        if depth > 48 {
            return Err("формула содержит слишком много вложенных выражений".into());
        }
        let mut left = match self.take() {
            Token::Number(value, false) => Expression::Real(value.into()),
            Token::Number(value, true) => Expression::Imaginary(value.into()),
            Token::Text(value) => Expression::Text(value.replace("\"\"", "\"")),
            Token::Id(name) if !name.ends_with('.') => Expression::Id(name.into()),
            Token::Mark('(') => {
                let inner = self.expr(0, depth + 1)?;
                self.expect(Token::Mark(')'))?;
                Expression::Parenthesized(Box::new(inner))
            }
            Token::Mark('[') => self.matrix(depth)?,
            Token::Op("minus") => {
                let operand = self.expr(5, depth + 1)?;
                let reverse_sign = |number: String| match number.strip_prefix('-') {
                    Some(absolute) => absolute.to_owned(),
                    None => format!("-{number}"),
                };
                match operand {
                    Expression::Real(number) => Expression::Real(reverse_sign(number)),
                    Expression::Imaginary(number) => Expression::Imaginary(reverse_sign(number)),
                    other => Expression::Operation("neg", vec![other]),
                }
            }
            Token::Op("plus") => self.expr(5, depth + 1)?,
            _ => return Err("ожидалось число, имя или выражение в скобках".into()),
        };
        loop {
            match self.current() {
                Token::Mark('(') => {
                    let Expression::Id(name) = left else {
                        return Err("перед скобками требуется имя функции".into());
                    };
                    self.take();
                    if name == "prog" {
                        let mut stmts = Vec::new();
                        if self.current() != Token::Mark(')') {
                            stmts.push(self.stmt(depth + 1)?);
                            while self.current() == Token::Mark(';') {
                                self.take();
                                if self.current() == Token::Mark(')') {
                                    break;
                                }
                                stmts.push(self.stmt(depth + 1)?);
                                if stmts.len() > 64 {
                                    return Err("слишком много строк в программном блоке".into());
                                }
                            }
                        }
                        self.expect(Token::Mark(')'))?;
                        left = Expression::Program(stmts);
                    } else {
                        left = Expression::Call(name, self.arguments(')', depth)?);
                    }
                }
                Token::Mark('[') => {
                    self.take();
                    let args = self.arguments(']', depth)?;
                    if !(1..=2).contains(&args.len()) {
                        return Err("ожидалось один или два индекса".into());
                    }
                    left = Expression::Index(Box::new(left), args);
                }
                Token::Op(op) if precedence(op) >= minimum => {
                    self.take();
                    let right = self.expr(precedence(op) + u8::from(op != "pow"), depth + 1)?;
                    left = if op == "range" {
                        Expression::Span(vec![left, right])
                    } else {
                        Expression::Operation(op, vec![left, right])
                    };
                }
                _ => break,
            }
        }
        Ok(left)
    }
}

fn description(token: Token<'_>) -> String {
    match token {
        Token::Mark(mark) => format!("«{mark}»"),
        Token::End => "окончание формулы".into(),
        _ => "продолжение формулы".into(),
    }
}

fn tag(name: &str, body: &str) -> String {
    format!("<ml:{name}>{body}</ml:{name}>")
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn id(name: &str) -> String {
    if let Some((name, subscript)) = name.split_once('.') {
        format!(
            "<ml:id subscript=\"{}\" xml:space=\"preserve\">{}</ml:id>",
            escape(subscript),
            escape(name)
        )
    } else {
        format!("<ml:id xml:space=\"preserve\">{}</ml:id>", escape(name))
    }
}

fn args_xml(args: &[Expression]) -> Calc<String> {
    let joined = args
        .iter()
        .map(Expression::xml)
        .collect::<Calc<Vec<_>>>()?
        .join("");
    Ok(if args.len() > 1 {
        tag("sequence", &joined)
    } else {
        joined
    })
}

fn span_xml(args: &[Expression]) -> Calc<String> {
    let body = match args {
        [first, last] => first.xml()? + &last.xml()?,
        [first, next, last] => tag("sequence", &(first.xml()? + &next.xml()?)) + &last.xml()?,
        _ => {
            return Err(
                "range требует первое и последнее значения либо первое, второе и последнее".into(),
            )
        }
    };
    Ok(tag("range", &body))
}

impl Expression {
    fn target(&self) -> Calc<String> {
        match self {
            Self::Id(_) => self.xml(),
            Self::Index(array, _) if matches!(**array, Self::Id(_)) => self.xml(),
            Self::Call(name, args) if args.iter().all(|arg| matches!(arg, Self::Id(_))) => {
                let body = args
                    .iter()
                    .map(Self::xml)
                    .collect::<Calc<Vec<_>>>()?
                    .join("");
                Ok(tag("function", &(id(name) + &tag("boundVars", &body))))
            }
            _ => Err("слева от := ожидается имя, функция или элемент массива".into()),
        }
    }

    fn xml(&self) -> Calc<String> {
        Ok(match self {
            Self::Real(v) => tag("real", v),
            Self::Text(text) => {
                if text.chars().any(|c| matches!(c, '\0'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' | '\u{fffe}' | '\u{ffff}')) {
                    return Err("недопустимый символ XML в строке формулы".into());
                }
                format!(
                    "<ml:str xml:space=\"preserve\">{}</ml:str>",
                    escape(text).replace('\r', "&#13;")
                )
            }
            Self::Imaginary(v) => format!("<ml:imag symbol=\"i\">{v}</ml:imag>"),
            Self::Id(name) => id(name),
            Self::Parenthesized(value) => tag("parens", &value.xml()?),
            Self::Operation(op, args) => {
                let body = args
                    .iter()
                    .map(Self::xml)
                    .collect::<Calc<Vec<_>>>()?
                    .join("");
                tag("apply", &format!("<ml:{op}/>{body}"))
            }
            Self::Call(name, args) if name == "range" => span_xml(args)?,
            Self::Call(name, args)
                if matches!(
                    name.as_str(),
                    "sqrt" | "abs" | "conj" | "transpose" | "det" | "factorial"
                ) =>
            {
                let [operand] = args.as_slice() else {
                    return Err(format!("{name} требует один аргумент"));
                };
                let op = match name.as_str() {
                    "abs" => "absval",
                    "conj" => "conjugate",
                    "det" => "determinant",
                    other => other,
                };
                tag("apply", &format!("<ml:{op}/>{}", operand.xml()?))
            }
            Self::Call(name, args) => tag("apply", &(id(name) + &args_xml(args)?)),
            Self::Index(base, args) => tag(
                "apply",
                &(String::from("<ml:indexer/>") + &base.xml()? + &args_xml(args)?),
            ),
            Self::Span(args) => span_xml(args)?,
            Self::Matrix(rows, cols, entries) => {
                let mut body = matrix_order_comment();
                for cell in column_major_indices(*rows, *cols) {
                    body.push_str(&entries[cell].xml()?);
                }
                format!("<ml:matrix rows=\"{rows}\" cols=\"{cols}\">{body}</ml:matrix>")
            }
            Self::LocalAssign(name, rhs) => tag("localDefine", &(id(name) + &rhs.stmt_xml()?)),
            Self::LocalIndexedAssign(name, indices, rhs) => {
                let target = tag(
                    "apply",
                    &(String::from("<ml:indexer/>") + &id(name) + &args_xml(indices)?),
                );
                tag("localDefine", &(target + &rhs.stmt_xml()?))
            }
            Self::Program(stmts) => {
                let body = stmts
                    .iter()
                    .map(Self::stmt_xml)
                    .collect::<Calc<Vec<_>>>()?
                    .join("");
                tag("program", &body)
            }
        })
    }

    fn stmt_xml(&self) -> Calc<String> {
        match self {
            Self::Call(name, args) if name == "if" && (2..=3).contains(&args.len()) => {
                let cond = args[0].xml()?;
                let then_part = args[1].stmt_xml()?;
                let else_part = if args.len() == 3 {
                    tag("otherwise", &args[2].stmt_xml()?)
                } else {
                    String::new()
                };
                Ok(tag("if", &(cond + &then_part + &else_part)))
            }
            Self::Call(name, args) if name == "for" && args.len() == 3 => {
                let Expression::Id(var) = &args[0] else {
                    return Err("for требует имя переменной-счётчика первым аргументом".into());
                };
                Ok(tag(
                    "for",
                    &(id(var) + &args[1].xml()? + &args[2].stmt_xml()?),
                ))
            }
            Self::Call(name, args) if name == "while" && args.len() == 2 => {
                Ok(tag("while", &(args[0].xml()? + &args[1].stmt_xml()?)))
            }
            Self::Call(name, args) if name == "return" && args.len() == 1 => {
                Ok(tag("return", &args[0].xml()?))
            }
            Self::Call(name, args) if name == "break" && args.is_empty() => {
                Ok("<ml:break/>".into())
            }
            Self::Call(name, args) if name == "continue" && args.is_empty() => {
                Ok("<ml:continue/>".into())
            }
            _ => self.xml(),
        }
    }
}

#[derive(Default)]
pub struct FormulaSource {
    pub statement: Range<usize>,
    pub input_number: Option<Range<usize>>,
    pub source: Option<String>,
    pub native_symbolic_commands: bool,
    eval_in_definition: bool,
    unit_override: Option<Range<usize>>,
    namespaces: String,
}

impl FormulaSource {
    pub fn shift_after_opening_tag(&mut self, old_end: usize, delta: isize) {
        for range in std::iter::once(&mut self.statement)
            .chain(&mut self.input_number)
            .chain(&mut self.unit_override)
        {
            if range.start >= old_end {
                range.start = range.start.checked_add_signed(delta).unwrap();
                range.end = range.end.checked_add_signed(delta).unwrap();
            }
        }
    }

    pub fn from_statement(statement: Xml<'_, '_>, editable: bool) -> Option<Self> {
        if !matches!(
            kind(statement),
            "define"
                | "globalDefine"
                | "eval"
                | "symEval"
                | "real"
                | "str"
                | "imag"
                | "complex"
                | "apply"
                | "id"
                | "parens"
                | "matrix"
                | "range"
                | "program"
        ) {
            return None;
        }
        let definition_body = (named(statement, ML, "define")
            || named(statement, ML, "globalDefine"))
        .then(|| elements(statement).nth(1))
        .flatten();
        let expression = definition_body.unwrap_or(statement);
        let input_number = if editable {
            let body = eval_operand(expression);
            if named(body, ML, "real") {
                Some(body.range())
            } else {
                elements(body)
                    .nth(1)
                    .filter(|&n| named(n, ML, "real"))
                    .map(|n| n.range())
            }
        } else {
            None
        };
        let unit_override = if named(expression, ML, "eval") {
            elements(expression)
                .find(|&n| named(n, ML, "unitOverride"))
                .map(|n| n.range())
        } else {
            None
        };
        let namespaces = if unit_override.is_some() {
            expression
                .namespaces()
                .filter_map(|namespace| match namespace.name() {
                    Some("ml" | "xml") => None,
                    Some(name) => Some(format!(" xmlns:{name}=\"{}\"", escape(namespace.uri()))),
                    None => Some(format!(" xmlns=\"{}\"", escape(namespace.uri()))),
                })
                .collect::<String>()
        } else {
            String::new()
        };
        Some(Self {
            statement: statement.range(),
            input_number,
            source: print_formula(statement, 0).ok(),
            native_symbolic_commands: statement.descendants().any(|node| {
                named(node, ML, "command")
                    && node
                        .parent()
                        .is_some_and(|parent| named(parent, ML, "symEval"))
            }),
            eval_in_definition: definition_body.is_some() && named(expression, ML, "eval"),
            unit_override,
            namespaces,
        })
    }

    pub fn replacement(&self, xml: &str, source: &str) -> Calc<String> {
        self.replacement_with_matrix_size(xml, source)
            .map(|(xml, _)| xml)
    }

    /// Also returns the minimum worksheet size for a top-level matrix literal.
    pub fn replacement_with_matrix_size(
        &self,
        xml: &str,
        source: &str,
    ) -> Calc<(String, Option<(usize, usize)>)> {
        if self.native_symbolic_commands {
            return Err("правка импортированных символьных команд пока не поддерживается".into());
        }
        if source.len() > MAX_FORMULA_BYTES {
            return Err("формула слишком длинная".into());
        }
        let mut parser = Parser {
            tokens: tokenize(source)?,
            index: 0,
        };
        let left = parser.expr(0, 0)?;
        let unit = self
            .unit_override
            .as_ref()
            .map_or("", |range| &xml[range.clone()]);
        let (name, body, size) = if matches!(parser.current(), Token::Assign | Token::GlobalAssign)
        {
            let is_global = parser.take() == Token::GlobalAssign;
            let rhs = parser.expr(0, 0)?;
            let size = matrix_region_size(&rhs);
            let rhs = rhs.xml()?;
            let show_value = parser.current() == Token::Mark('=') || self.eval_in_definition;
            if parser.current() == Token::Mark('=') {
                parser.take();
            }
            let body = if show_value {
                tag("eval", &(rhs + unit))
            } else {
                rhs
            };
            (
                if is_global { "globalDefine" } else { "define" },
                left.target()? + &body,
                size,
            )
        } else if parser.current() == Token::SymEval {
            parser.take();
            ("symEval", left.xml()?, matrix_region_size(&left))
        } else {
            if parser.current() == Token::Mark('=') {
                parser.take();
            }
            ("eval", left.xml()? + unit, matrix_region_size(&left))
        };
        parser.expect(Token::End)?;
        Ok((
            format!(
                "<ml:{name} xmlns:ml=\"{ML}\"{}>{body}</ml:{name}>",
                self.namespaces
            ),
            size,
        ))
    }
}

fn fragment(name: &str, content: &str) -> String {
    format!("<ml:{name} xmlns:ml=\"{ML}\">{content}</ml:{name}>")
}

pub fn literal(value: f64) -> String {
    fragment("real", &value.to_string())
}

fn print_formula(node: Xml<'_, '_>, level: usize) -> Calc<String> {
    if level > 48 {
        return Err("слишком большая глубина".into());
    }
    let print = |n| print_formula(n, level + 1);
    let list = |nodes: &[Xml<'_, '_>]| {
        nodes
            .iter()
            .map(|&n| print_formula(n, level + 1))
            .collect::<Calc<Vec<_>>>()
            .map(|v| v.join(", "))
    };
    let items: Vec<_> = elements(node).take(513).collect();
    if items.len() == 513 {
        return Err("слишком много элементов".into());
    }
    let result = match (kind(node), items.as_slice()) {
        ("define", [left, right, ..]) => {
            let nested_eval = named(*right, ML, "eval");
            let suffix = if nested_eval { " =" } else { "" };
            format!(
                "{} := {}{suffix}",
                print(*left)?,
                print(eval_operand(*right))?
            )
        }
        ("globalDefine", [left, right, ..]) => {
            let nested_eval = named(*right, ML, "eval");
            let suffix = if nested_eval { " =" } else { "" };
            format!(
                "{} === {}{suffix}",
                print(*left)?,
                print(eval_operand(*right))?
            )
        }
        ("eval", [value, ..]) => format!("{} =", print(*value)?),
        ("symEval", [value, rest @ ..]) => {
            let commands = rest
                .iter()
                .copied()
                .filter(|&part| named(part, ML, "command"))
                .map(|command| {
                    let field = elements(command)
                        .next()
                        .ok_or("пустая символьная команда")?;
                    print(field)
                })
                .collect::<Calc<Vec<_>>>()?;
            format!("{} -> {}", print(*value)?, commands.join("; "))
                .trim_end()
                .to_owned()
        }
        ("id", _) => identifier(node)?,
        ("real", _) => node.text().unwrap_or_default().trim().into(),
        ("str", _) => crate::data_io::quote_formula_text(node.text().unwrap_or_default()),
        ("imag", _) => format!("{}i", node.text().unwrap_or_default().trim()),
        ("complex", [real, imaginary]) => format!("({} + {})", print(*real)?, print(*imaginary)?),
        ("parens", [value]) => format!("({})", print(*value)?),
        ("function", [name, args]) => format!("{}({})", print(*name)?, print(*args)?),
        ("boundVars" | "sequence", args) => list(args)?,
        ("range", args) => format!("range({})", list(args)?),
        ("program", stmts) => {
            let parts = stmts
                .iter()
                .map(|&n| print_formula(n, level + 1))
                .collect::<Calc<Vec<_>>>()?;
            format!("prog({})", parts.join("; "))
        }
        ("localDefine", [lhs, rhs, ..]) => format!("{} <- {}", print(*lhs)?, print(*rhs)?),
        ("if", [cond, then_n]) => format!("if({}, {})", print(*cond)?, print(*then_n)?),
        ("if", [cond, then_n, else_n]) => {
            let else_text = if named(*else_n, ML, "otherwise") {
                let inner: Vec<_> = elements(*else_n).collect();
                if let [one] = inner.as_slice() {
                    print(*one)?
                } else {
                    format!(
                        "prog({})",
                        inner
                            .iter()
                            .map(|&n| print_formula(n, level + 1))
                            .collect::<Calc<Vec<_>>>()?
                            .join("; ")
                    )
                }
            } else {
                print(*else_n)?
            };
            format!("if({}, {}, {else_text})", print(*cond)?, print(*then_n)?)
        }
        ("otherwise", body) => format!(
            "prog({})",
            body.iter()
                .map(|&n| print_formula(n, level + 1))
                .collect::<Calc<Vec<_>>>()?
                .join("; ")
        ),
        ("for", [var, iter, body]) => format!(
            "for({}, {}, {})",
            print(*var)?,
            print(*iter)?,
            print(*body)?
        ),
        ("while", [cond, body]) => format!("while({}, {})", print(*cond)?, print(*body)?),
        ("return", [val]) => format!("return({})", print(*val)?),
        ("break", _) => "break()".into(),
        ("continue", _) => "continue()".into(),
        ("matrix", _) => {
            let entries = matrix_cells(node)?;
            let cols = node
                .attribute("cols")
                .and_then(|c| c.parse::<usize>().ok())
                .filter(|&c| c > 0 && c <= entries.len() && entries.len() % c == 0)
                .ok_or("неверная матрица")?;
            let rows = entries.chunks(cols).map(list).collect::<Calc<Vec<_>>>()?;
            format!("[{}]", rows.join("; "))
        }
        ("apply", [op, args @ ..]) => {
            let tag = kind(*op);
            match (tag, args) {
                ("id", _) => format!("{}({})", print(*op)?, list(args)?),
                ("Find" | "Minerr" | "Minimize" | "Maximize", _) => {
                    format!("{tag}({})", list(args)?)
                }
                ("indexer", [array, indices @ ..]) => {
                    format!("{}[{}]", print(*array)?, list(indices)?)
                }
                ("neg" | "minus", [value]) => format!("-({})", print(*value)?),
                (
                    "sqrt" | "absval" | "conjugate" | "transpose" | "determinant" | "factorial",
                    [value],
                ) => {
                    let name = match tag {
                        "absval" => "abs",
                        "conjugate" => "conj",
                        "determinant" => "det",
                        other => other,
                    };
                    format!("{name}({})", print(*value)?)
                }
                (operation, [a, b]) => {
                    let symbol = match operation {
                        "plus" => "+",
                        "minus" => "-",
                        "mult" | "scale" => "*",
                        "div" => "/",
                        "pow" => "^",
                        "equal" => "==",
                        "notEqual" => "!=",
                        "lessThan" => "<",
                        "greaterThan" => ">",
                        "lessOrEqual" => "<=",
                        "greaterOrEqual" => ">=",
                        _ => return Err("операция без текстовой записи".into()),
                    };
                    format!("({} {symbol} {})", print(*a)?, print(*b)?)
                }
                _ => return Err("операция без текстовой записи".into()),
            }
        }
        _ => return Err("выражение без текстовой записи".into()),
    };
    if result.len() > MAX_FORMULA_BYTES {
        return Err("формула слишком длинная".into());
    }
    Ok(result)
}

pub fn patch(xml: &str, mut changes: Vec<(Range<usize>, String)>) -> Calc<String> {
    if changes.is_empty() {
        return Ok(xml.into());
    }
    changes.sort_by_key(|(range, _)| range.start);
    let mut result = String::with_capacity(xml.len());
    let mut last = 0;
    for (range, replacement) in changes {
        if range.start < last || range.end < range.start || xml.get(range.clone()).is_none() {
            return Err("области замены в XML пересекаются или выходят за границы".into());
        }
        result.push_str(&xml[last..range.start]);
        result.push_str(&replacement);
        last = range.end;
    }
    result.push_str(&xml[last..]);
    Ok(result)
}

pub fn export_xml(xml: &str, changed: bool) -> Calc<String> {
    let doc = Document::parse_with_options(
        xml,
        ParsingOptions {
            nodes_limit: 500_000,
            ..Default::default()
        },
    )
    .map_err(|err| err.to_string())?;
    let root = doc.root_element();
    let mut edits = Vec::new();
    let header_end = xml
        .strip_prefix("<?xml")
        .filter(|rest| rest.starts_with(char::is_whitespace))
        .and_then(|rest| rest.find("?>"))
        .map(|end| end + 7);
    let new_encoding = header_end.is_some_and(|end| {
        let header = xml[..end].to_ascii_lowercase();
        header.contains("encoding") && !header.contains("utf-8")
    });
    for region in root.descendants().filter(|&node| named(node, WS, "region")) {
        if let Some(legacy) = region.attribute_node((LIST_NS, "table-headers")) {
            edits.push((legacy.range(), String::new()));
            if table_header_node(region).is_none() {
                if let Some(math) = elements(region).find(|&node| named(node, WS, "math")) {
                    let end = math.range().end;
                    edits.push((end..end, table_header_comment(legacy.value())));
                }
            }
        }
    }
    if changed || new_encoding || !edits.is_empty() {
        for node in doc.root().descendants() {
            let cached = changed
                && node.parent().is_some_and(|parent| {
                    (named(node, ML, "result") && named(parent, ML, "eval"))
                        || (named(node, ML, "symResult") && named(parent, ML, "symEval"))
                });
            let rendering = changed
                && named(node, WS, "rendering")
                && node
                    .parent()
                    .is_some_and(|parent| elements(parent).any(|n| named(n, WS, "math")));
            let digest = node.parent().is_some_and(|parent| parent.is_root())
                && node
                    .pi()
                    .is_some_and(|pi| pi.target == "validation-md5-digest");
            if (cached || rendering || digest)
                && !node
                    .ancestors()
                    .skip(1)
                    .any(|parent| named(parent, ML, "symResult") || named(parent, ML, "result"))
            {
                edits.push((node.range(), String::new()));
            }
        }
    }
    let declaration = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>";
    if let Some(end) = header_end.filter(|_| new_encoding) {
        edits.push((0..end, declaration.into()));
    } else if header_end.is_none() && root.range().start == 0 {
        edits.push((0..0, format!("{declaration}\n")));
    }
    patch(xml, edits)
}

pub fn write_copy(path: &Path, xml: &str) -> Calc<()> {
    let mut file = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::AlreadyExists {
                format!(
                    "Файл уже существует. Укажите новое имя для копии: {}",
                    path.display()
                )
            } else {
                format!("{}: {error}", path.display())
            }
        })?;
    if let Err(error) = file.write_all(xml.as_bytes()).and_then(|_| file.sync_all()) {
        drop(file);
        let _ = std::fs::remove_file(path);
        return Err(format!("Не удалось записать копию: {error}"));
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AxisNumber {
    #[default]
    General,
    Decimal,
    Scientific,
    Engineering,
    Fraction,
}

impl AxisNumber {
    pub const ALL: [(Self, &'static str); 5] = [
        (Self::General, "Общий"),
        (Self::Decimal, "Десятичный"),
        (Self::Scientific, "Научный"),
        (Self::Engineering, "Инженерный"),
        (Self::Fraction, "Дробь"),
    ];
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartLine {
    #[default]
    Solid,
    Dashed,
    Points,
    Steps,
    Stems,
    Columns,
}

impl ChartLine {
    pub const ALL: [(Self, &'static str); 6] = [
        (Self::Solid, "Сплошная"),
        (Self::Dashed, "Штриховая"),
        (Self::Points, "Точки"),
        (Self::Steps, "Ступени"),
        (Self::Stems, "Стержни"),
        (Self::Columns, "Столбцы"),
    ];

    pub fn for_plot(self, is_polar: bool) -> Self {
        if self == Self::Columns && is_polar {
            Self::Stems
        } else {
            self
        }
    }
}

/// Fraction from the lower edge for a stem's zero or visible baseline.
pub fn stem_base_fraction([min, max]: [f64; 2], logarithmic: bool) -> f64 {
    if logarithmic {
        0.
    } else {
        ((-min) / (max - min)).clamp(0., 1.)
    }
}

/// Common width for columns in one trace, measured in projected X coordinates.
pub fn chart_column_width(xs: impl Iterator<Item = f64>, plot_width: f64) -> f64 {
    let mut xs: Vec<_> = xs.collect();
    xs.sort_unstable_by(f64::total_cmp);
    let spacing = xs
        .windows(2)
        .map(|pair| pair[1] - pair[0])
        .filter(|&gap| gap > 0.)
        .fold(f64::INFINITY, f64::min);
    (spacing * 0.7).min(plot_width * 0.05).max(1.)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartMarker {
    #[default]
    Auto,
    None,
    Circle,
    CircleOutline,
    Square,
    Diamond,
    Triangle,
    Cross,
}

impl ChartMarker {
    pub const ALL: [(Self, &'static str); 8] = [
        (Self::Auto, "Авто"),
        (Self::None, "Без символа"),
        (Self::Circle, "Круг"),
        (Self::CircleOutline, "Окружность"),
        (Self::Square, "Квадрат"),
        (Self::Diamond, "Ромб"),
        (Self::Triangle, "Треугольник"),
        (Self::Cross, "Крест"),
    ];

    fn xml_name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::None => "none",
            Self::Circle => "circle",
            Self::CircleOutline => "circle-outline",
            Self::Square => "square",
            Self::Diamond => "diamond",
            Self::Triangle => "triangle",
            Self::Cross => "cross",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AxisPlacement {
    Edges,
    #[default]
    Center,
    Hidden,
}

impl AxisPlacement {
    pub const ALL: [(Self, &'static str); 3] = [
        (Self::Edges, "По краям"),
        (Self::Center, "По центру"),
        (Self::Hidden, "Не отображать"),
    ];

    /// Positions of the Y and X axis lines as fractions from the left and bottom.
    pub fn positions(self, bounds: [[f64; 2]; 2], logarithmic: [bool; 2]) -> [Option<f64>; 2] {
        match self {
            Self::Edges => [Some(0.); 2],
            Self::Hidden => [None; 2],
            Self::Center => std::array::from_fn(|i| {
                let [min, max] = bounds[i];
                (!logarithmic[i] && min < 0. && max > 0.).then(|| -min / (max - min))
            }),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChartTraceStyle {
    pub label: String,
    pub color: Option<[u8; 3]>,
    pub line: ChartLine,
    /// Zero uses the renderer's default width.
    pub width: u8,
    pub marker: ChartMarker,
    /// Diameter in pixels. Zero uses the renderer's default size.
    pub marker_size: u8,
    /// One marker per this many valid points. Zero uses automatic spacing.
    pub marker_every: u16,
    pub secondary_y: bool,
    /// Worksheet variable containing the symmetric vertical uncertainty.
    pub y_error: String,
}

impl ChartTraceStyle {
    pub fn line_width(&self, default: f32) -> f32 {
        if self.width == 0 {
            default
        } else {
            f32::from(self.width.min(8))
        }
    }

    pub fn marker_shape(&self, global_markers: bool) -> Option<ChartMarker> {
        match self.marker {
            ChartMarker::Auto => {
                (global_markers || self.line == ChartLine::Points).then_some(ChartMarker::Circle)
            }
            ChartMarker::None => None,
            shape => Some(shape),
        }
    }

    pub fn marker_diameter(&self, default: f32) -> f32 {
        if self.marker_size == 0 {
            default
        } else {
            f32::from(self.marker_size.clamp(3, 16))
        }
    }

    pub fn marker_stride(&self, auto_stride: usize) -> usize {
        match self.marker_every {
            0 if self.line == ChartLine::Points => 1,
            0 => auto_stride.max(1),
            every => usize::from(every.min(1000)),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LegendPlacement {
    #[default]
    Above,
    UpperLeft,
    UpperRight,
    LowerLeft,
    LowerRight,
    Below,
}

impl LegendPlacement {
    pub const ALL: [(Self, &'static str); 6] = [
        (Self::Above, "Над графиком"),
        (Self::UpperLeft, "Сверху слева"),
        (Self::UpperRight, "Сверху справа"),
        (Self::LowerLeft, "Снизу слева"),
        (Self::LowerRight, "Снизу справа"),
        (Self::Below, "Под графиком"),
    ];

    pub fn is_corner(self) -> bool {
        !matches!(self, Self::Above | Self::Below)
    }

    pub(crate) fn xml_name(self) -> &'static str {
        match self {
            Self::Above => "above",
            Self::UpperLeft => "upper-left",
            Self::UpperRight => "upper-right",
            Self::LowerLeft => "lower-left",
            Self::LowerRight => "lower-right",
            Self::Below => "below",
        }
    }

    pub fn corner_box(self, plot: [f64; 4], series_count: usize) -> Option<LegendBox> {
        if !self.is_corner() || series_count == 0 {
            return None;
        }
        let [left, top, right, bottom] = plot;
        let width = (right - left - 12.).min(155.);
        let height = (bottom - top - 12.).min(16. * series_count as f64 + 8.);
        if width < 24. || height < 8. + 12. * series_count as f64 {
            return None;
        }
        let x = if matches!(self, Self::UpperRight | Self::LowerRight) {
            right - width - 6.
        } else {
            left + 6.
        };
        let y = if matches!(self, Self::LowerLeft | Self::LowerRight) {
            bottom - height - 6.
        } else {
            top + 6.
        };
        Some(LegendBox {
            x,
            y,
            width,
            height,
        })
    }
}

pub struct LegendBox {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl LegendBox {
    pub fn row_y(&self, series: usize, count: usize) -> f64 {
        self.y + 4. + series as f64 * (self.height - 8.) / count as f64
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChartAppearance {
    pub grid: [bool; 2],
    pub numbers: [bool; 2],
    pub divisions: [u8; 2],
    pub axes: AxisPlacement,
    pub number: AxisNumber,
    pub digits: u8,
    pub trailing_zeros: bool,
    /// General format uses scientific notation for magnitudes at least 10 to this power.
    pub exponential_threshold: Option<u8>,
    pub title: String,
    pub title_below: bool,
    pub legend_placement: LegendPlacement,
    pub traces: [ChartTraceStyle; 4],
}

impl Default for ChartAppearance {
    fn default() -> Self {
        Self {
            grid: [true; 2],
            numbers: [true; 2],
            divisions: [4; 2],
            axes: AxisPlacement::Center,
            number: AxisNumber::General,
            digits: 3,
            trailing_zeros: false,
            exponential_threshold: None,
            title: String::new(),
            title_below: false,
            legend_placement: LegendPlacement::Above,
            traces: Default::default(),
        }
    }
}

impl ChartAppearance {
    pub const MAX_EXPONENTIAL_THRESHOLD: u8 = 15;

    pub fn tick(&self, n: f64) -> String {
        let digits = usize::from(self.digits.min(12));
        let fixed = |value: f64, digits: usize| {
            let s = format!("{value:.digits$}");
            if self.trailing_zeros || digits == 0 {
                s
            } else {
                s.trim_end_matches('0').trim_end_matches('.').into()
            }
        };
        let scientific = || {
            let text = format!("{n:.digits$e}");
            if self.trailing_zeros || digits == 0 {
                return text;
            }
            if let Some((mantissa, exponent)) = text.split_once('e') {
                return format!(
                    "{}e{exponent}",
                    mantissa.trim_end_matches('0').trim_end_matches('.')
                );
            }
            text
        };
        match self.number {
            AxisNumber::General => {
                let cutoff = self.exponential_threshold.map_or(10_000., |power| {
                    10_f64.powi(i32::from(power.min(Self::MAX_EXPONENTIAL_THRESHOLD)))
                });
                if n.abs() >= cutoff || (n != 0. && n.abs() < 0.001) {
                    if self.exponential_threshold.is_some() {
                        scientific()
                    } else {
                        format!("{n:.1e}")
                    }
                } else {
                    fixed(n, digits)
                }
            }
            AxisNumber::Decimal => fixed(n, digits),
            AxisNumber::Scientific => scientific(),
            AxisNumber::Engineering if n != 0. && n.is_normal() => {
                let power = (n.abs().log10() / 3.).floor() as i32 * 3;
                format!("{}e{power}", fixed(n / 10_f64.powi(power), digits))
            }
            AxisNumber::Engineering => scientific(),
            AxisNumber::Fraction if n.abs() < 1e12 => {
                let best = (1..=100)
                    .map(|den| {
                        let num = (n * f64::from(den)).round();
                        (num, den, (n - num / f64::from(den)).abs())
                    })
                    .find(|&(_, _, error)| error <= 10_f64.powi(-(digits as i32 + 1)));
                match best {
                    Some((num, 1, _)) => format!("{num:.0}"),
                    Some((num, den, _)) => format!("{num:.0}/{den}"),
                    None => fixed(n, digits),
                }
            }
            AxisNumber::Fraction => fixed(n, digits),
        }
    }

    fn xml_attrs(&self, out: &mut String) {
        let default = Self::default();
        if self == &default {
            return;
        }
        for (i, axis) in ["x", "y"].into_iter().enumerate() {
            if !self.grid[i] {
                out.push_str(&format!(" grid-{axis}=\"false\""));
            }
            if !self.numbers[i] {
                out.push_str(&format!(" numbers-{axis}=\"false\""));
            }
            if self.divisions[i] != default.divisions[i] {
                out.push_str(&format!(" divisions-{axis}=\"{}\"", self.divisions[i]));
            }
        }
        match self.axes {
            AxisPlacement::Edges => out.push_str(" axes=\"edges\""),
            AxisPlacement::Hidden => out.push_str(" axes=\"hidden\""),
            AxisPlacement::Center => {}
        }
        if self.number != default.number {
            let index = AxisNumber::ALL
                .iter()
                .position(|&(kind, _)| kind == self.number)
                .unwrap_or(0);
            out.push_str(&format!(" axis-number=\"{index}\""));
        }
        if self.digits != default.digits {
            out.push_str(&format!(" axis-digits=\"{}\"", self.digits));
        }
        if self.trailing_zeros {
            out.push_str(" axis-zeros=\"true\"");
        }
        if let Some(power) = self.exponential_threshold {
            out.push_str(&format!(
                " axis-exponential-threshold=\"{}\"",
                power.min(Self::MAX_EXPONENTIAL_THRESHOLD)
            ));
        }
        if !self.title.trim().is_empty() {
            out.push_str(&format!(" title=\"{}\"", escape(self.title.trim())));
        }
        if self.title_below {
            out.push_str(" title-below=\"true\"");
        }
        if self.legend_placement != LegendPlacement::Above {
            out.push_str(&format!(
                " legend-placement=\"{}\"",
                self.legend_placement.xml_name()
            ));
        }
        for (i, trace) in self.traces.iter().enumerate() {
            if !trace.label.trim().is_empty() {
                out.push_str(&format!(
                    " trace-{i}-label=\"{}\"",
                    escape(trace.label.trim())
                ));
            }
            if let Some([r, g, b]) = trace.color {
                out.push_str(&format!(" trace-{i}-color=\"{r:02x}{g:02x}{b:02x}\""));
            }
            if trace.width != 0 {
                out.push_str(&format!(" trace-{i}-width=\"{}\"", trace.width.min(8)));
            }
            if trace.marker != ChartMarker::Auto {
                out.push_str(&format!(
                    " trace-{i}-marker=\"{}\"",
                    trace.marker.xml_name()
                ));
            }
            if trace.marker_size != 0 {
                out.push_str(&format!(
                    " trace-{i}-marker-size=\"{}\"",
                    trace.marker_size.clamp(3, 16)
                ));
            }
            if trace.marker_every != 0 {
                out.push_str(&format!(
                    " trace-{i}-marker-every=\"{}\"",
                    trace.marker_every.min(1000)
                ));
            }
            if trace.secondary_y {
                out.push_str(&format!(" trace-{i}-y2=\"true\""));
            }
            if !trace.y_error.trim().is_empty() {
                out.push_str(&format!(
                    " trace-{i}-y-error=\"{}\"",
                    escape(trace.y_error.trim())
                ));
            }
            let line = match trace.line {
                ChartLine::Solid => continue,
                ChartLine::Dashed => "dashed",
                ChartLine::Points => "points",
                ChartLine::Steps => "steps",
                ChartLine::Stems => "stems",
                ChartLine::Columns => "columns",
            };
            out.push_str(&format!(" trace-{i}-line=\"{line}\""));
        }
    }

    fn from_node(node: Xml<'_, '_>) -> Self {
        let parse = |name: &str| {
            node.attribute(name)
                .and_then(|text| text.parse::<u8>().ok())
        };
        let mut appearance = Self {
            axes: match node.attribute("axes") {
                Some("edges") => AxisPlacement::Edges,
                Some("hidden") => AxisPlacement::Hidden,
                _ => AxisPlacement::Center,
            },
            number: parse("axis-number")
                .and_then(|i| AxisNumber::ALL.get(usize::from(i)))
                .map(|&(kind, _)| kind)
                .unwrap_or_default(),
            digits: parse("axis-digits").unwrap_or(3).min(12),
            trailing_zeros: node.attribute("axis-zeros") == Some("true"),
            exponential_threshold: parse("axis-exponential-threshold")
                .map(|power| power.min(Self::MAX_EXPONENTIAL_THRESHOLD)),
            title: node.attribute("title").unwrap_or_default().into(),
            title_below: node.attribute("title-below") == Some("true"),
            legend_placement: node
                .attribute("legend-placement")
                .and_then(|name| {
                    LegendPlacement::ALL
                        .iter()
                        .find(|(p, _)| p.xml_name() == name)
                })
                .map(|(placement, _)| *placement)
                .unwrap_or_default(),
            ..Self::default()
        };
        for (i, axis) in ["x", "y"].into_iter().enumerate() {
            appearance.grid[i] = node.attribute(format!("grid-{axis}").as_str()) != Some("false");
            appearance.numbers[i] =
                node.attribute(format!("numbers-{axis}").as_str()) != Some("false");
            appearance.divisions[i] = parse(&format!("divisions-{axis}"))
                .unwrap_or(4)
                .clamp(1, 20);
        }
        for (i, trace) in appearance.traces.iter_mut().enumerate() {
            let attr = |key: &str| node.attribute(format!("trace-{i}-{key}").as_str());
            trace.label = attr("label").unwrap_or_default().into();
            trace.color = attr("color")
                .filter(|s| s.len() == 6)
                .and_then(|s| u32::from_str_radix(s, 16).ok())
                .map(|rgb| {
                    let [_, r, g, b] = rgb.to_be_bytes();
                    [r, g, b]
                });
            trace.width = parse(&format!("trace-{i}-width")).unwrap_or(0).min(8);
            trace.marker = attr("marker")
                .and_then(|name| {
                    ChartMarker::ALL
                        .iter()
                        .find(|(shape, _)| shape.xml_name() == name)
                })
                .map(|(shape, _)| *shape)
                .unwrap_or_default();
            trace.marker_size = parse(&format!("trace-{i}-marker-size"))
                .filter(|&size| size != 0)
                .map_or(0, |size| size.clamp(3, 16));
            trace.marker_every = attr("marker-every")
                .and_then(|text| text.parse::<u16>().ok())
                .unwrap_or(0)
                .min(1000);
            trace.secondary_y = attr("y2") == Some("true");
            trace.y_error = attr("y-error").unwrap_or_default().into();
            trace.line = match attr("line") {
                Some("dashed") => ChartLine::Dashed,
                Some("points") => ChartLine::Points,
                Some("steps") => ChartLine::Steps,
                Some("stems") => ChartLine::Stems,
                Some("columns") => ChartLine::Columns,
                _ => ChartLine::Solid,
            };
        }
        appearance
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SecondaryAxis {
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub logarithmic: bool,
    pub grid: bool,
    pub grid_color: [u8; 3],
    pub show_markers: bool,
    pub marker_values: [Option<f64>; 2],
    pub marker_expressions: [String; 2],
    pub marker_color: [u8; 3],
    pub numbers: bool,
    pub divisions: u8,
    pub label: String,
}

impl Default for SecondaryAxis {
    fn default() -> Self {
        Self {
            min: None,
            max: None,
            logarithmic: false,
            grid: false,
            grid_color: Self::DEFAULT_GRID_COLOR,
            show_markers: false,
            marker_values: [None; 2],
            marker_expressions: Default::default(),
            marker_color: Self::DEFAULT_MARKER_COLOR,
            numbers: true,
            divisions: 4,
            label: String::new(),
        }
    }
}

impl SecondaryAxis {
    pub const DEFAULT_GRID_COLOR: [u8; 3] = [220, 231, 245];
    pub const DEFAULT_MARKER_COLOR: [u8; 3] = [185, 54, 54];

    /// Visible marker positions as fractions measured upwards from the bottom of the plot.
    pub fn visible_markers(&self, [min, max]: [f64; 2]) -> impl Iterator<Item = (f64, f64)> + '_ {
        self.marker_values
            .iter()
            .take(if self.show_markers { 2 } else { 0 })
            .flatten()
            .filter_map(move |&value| {
                let mapped = if self.logarithmic {
                    value.log10()
                } else {
                    value
                };
                (mapped.is_finite() && min <= mapped && mapped <= max && max > min)
                    .then(|| (value, (mapped - min) / (max - min)))
            })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChartOptions {
    pub log_x: bool,
    pub log_y: bool,
    pub equal_scale: bool,
    pub markers: bool,
    pub show_legend: bool,
    pub x_min: Option<f64>,
    pub x_max: Option<f64>,
    pub y_min: Option<f64>,
    pub y_max: Option<f64>,
    pub x_label: String,
    pub y_label: String,
    pub y2_enabled: bool,
    pub axis_markers: [[Option<f64>; 2]; 3],
    pub polar_degrees: bool,
    pub polar_clockwise: bool,
    /// Retained when the right-hand axis is hidden.
    pub y2: Option<SecondaryAxis>,
    pub appearance: ChartAppearance,
    /// Resolved half-widths in display units. They are never stored in XMCD.
    pub error_margins: [Vec<f64>; 4],
}

impl Default for ChartOptions {
    fn default() -> Self {
        Self {
            log_x: false,
            log_y: false,
            equal_scale: false,
            markers: false,
            show_legend: true,
            x_min: None,
            x_max: None,
            y_min: None,
            y_max: None,
            x_label: String::new(),
            y_label: String::new(),
            y2_enabled: false,
            axis_markers: Default::default(),
            polar_degrees: false,
            polar_clockwise: false,
            y2: None,
            appearance: ChartAppearance::default(),
            error_margins: Default::default(),
        }
    }
}

impl ChartOptions {
    pub fn y_error_bounds(&self, series: usize, index: usize, y: f64) -> Option<[f64; 2]> {
        let margin = *self.error_margins.get(series)?.get(index)?;
        (margin > 0.).then_some([y - margin, y + margin])
    }

    pub fn polar_coordinates(&self, x: f64, y: f64) -> (f64, f64) {
        let angle = if self.polar_clockwise { -y } else { y }.atan2(x);
        let angle = if self.polar_degrees {
            angle.to_degrees()
        } else {
            angle
        };
        (x.hypot(y), angle)
    }

    pub fn radial_markers(
        &self,
        [[xmin, xmax], [ymin, ymax]]: [[f64; 2]; 2],
    ) -> impl Iterator<Item = f64> + '_ {
        let near = xmin.max(0.).max(-xmax).hypot(ymin.max(0.).max(-ymax));
        let far = xmin.abs().max(xmax.abs()).hypot(ymin.abs().max(ymax.abs()));
        self.axis_markers[2]
            .iter()
            .flatten()
            .copied()
            .filter(move |&radius| radius > 0. && near <= radius && radius <= far)
    }

    pub fn marker_positions(
        &self,
        axis: usize,
        [min, max]: [f64; 2],
        logarithmic: bool,
    ) -> impl Iterator<Item = (f64, f64)> + '_ {
        self.axis_markers[axis]
            .iter()
            .flatten()
            .filter_map(move |&value| {
                let mapped = if logarithmic { value.log10() } else { value };
                (mapped.is_finite() && min <= mapped && mapped <= max && max > min)
                    .then(|| (value, (mapped - min) / (max - min)))
            })
    }

    pub fn secondary_axis(&self, is_polar: bool) -> Option<&SecondaryAxis> {
        self.y2.as_ref().filter(|_| self.y2_enabled && !is_polar)
    }

    pub fn trace_uses_y2(&self, series: usize, is_polar: bool) -> bool {
        self.secondary_axis(is_polar).is_some()
            && self
                .appearance
                .traces
                .get(series)
                .is_some_and(|style| style.secondary_y)
    }

    pub fn axis_logarithmic(&self, is_polar: bool) -> [bool; 3] {
        [
            self.log_x && !is_polar,
            self.log_y && !is_polar,
            self.secondary_axis(is_polar)
                .is_some_and(|axis| axis.logarithmic),
        ]
    }

    /// X, Y and Y2 data ranges in linear or log10 plot coordinates.
    pub fn mapped_bounds<'a>(
        &self,
        curves: impl IntoIterator<Item = (usize, &'a [Option<[f64; 2]>])>,
        is_polar: bool,
    ) -> Option<[[f64; 2]; 3]> {
        let log = self.axis_logarithmic(is_polar);
        let map = |value: f64, log: bool| {
            (value.is_finite() && (!log || value > 0.)).then(|| {
                if log {
                    value.log10()
                } else {
                    value
                }
            })
        };
        let mut bounds = [[f64::INFINITY, f64::NEG_INFINITY]; 3];
        for (series, points) in curves {
            let y_axis = 1 + usize::from(self.trace_uses_y2(series, is_polar));
            let include_zero =
                self.appearance.traces.get(series).is_some_and(|style| {
                    matches!(style.line, ChartLine::Stems | ChartLine::Columns)
                });
            let mut has_samples = false;
            for (index, point) in points.iter().enumerate() {
                let Some([x, center]) = *point else { continue };
                if let (Some(x), Some(y)) = (map(x, log[0]), map(center, log[y_axis])) {
                    has_samples = true;
                    for (axis, value) in [(0, x), (y_axis, y)] {
                        bounds[axis][0] = bounds[axis][0].min(value);
                        bounds[axis][1] = bounds[axis][1].max(value);
                    }
                    if let Some(ends) = self.y_error_bounds(series, index, center) {
                        for end in ends.into_iter().filter_map(|v| map(v, log[y_axis])) {
                            bounds[y_axis][0] = bounds[y_axis][0].min(end);
                            bounds[y_axis][1] = bounds[y_axis][1].max(end);
                        }
                    }
                }
            }
            if include_zero && has_samples {
                for axis in (if is_polar { 0 } else { y_axis })..=y_axis {
                    if !log[axis] {
                        bounds[axis][0] = bounds[axis][0].min(0.);
                        bounds[axis][1] = bounds[axis][1].max(0.);
                    }
                }
            }
        }
        if !bounds[0][0].is_finite() {
            return None;
        }
        let (y2_min, y2_max) = self
            .secondary_axis(is_polar)
            .map_or((None, None), |axis| (axis.min, axis.max));
        for (i, (axis, (min, max))) in bounds
            .iter_mut()
            .zip([
                (self.x_min, self.x_max),
                (self.y_min, self.y_max),
                (y2_min, y2_max),
            ])
            .enumerate()
        {
            let min = min.and_then(|v| map(v, log[i]));
            let max = max.and_then(|v| map(v, log[i]));
            if axis[0].is_finite() {
                let span = axis[1] - axis[0];
                let padding = if span < 1e-12 {
                    if log[i] {
                        0.5
                    } else {
                        (axis[0].abs() * 0.1).max(1.)
                    }
                } else {
                    span * 0.05
                };
                axis[0] -= padding;
                axis[1] += padding;
            } else {
                *axis = match (min, max) {
                    (Some(min), None) => [min, min + 1.],
                    (None, Some(max)) => [max - 1., max],
                    _ => [0., 1.],
                };
            }
            if let Some(min) = min {
                axis[0] = min;
            }
            if let Some(max) = max {
                axis[1] = max;
            }
            if axis[0] >= axis[1] {
                axis[1] = axis[0] + 1.;
            }
        }
        bounds
            .iter()
            .all(|[min, max]| {
                let span = max - min;
                span.is_finite() && span > 0.
            })
            .then_some(bounds)
    }

    fn xml_attrs(&self) -> String {
        let mut out = String::new();
        for (axis, values) in ["x", "y", "radius"].into_iter().zip(&self.axis_markers) {
            for (slot, value) in values.iter().enumerate() {
                if let Some(value) = value {
                    out.push_str(&format!(" {axis}-marker-{}=\"{value}\"", slot + 1));
                }
            }
        }
        if self.polar_degrees {
            out.push_str(" polar-degrees=\"true\"");
        }
        if self.polar_clockwise {
            out.push_str(" polar-clockwise=\"true\"");
        }
        if self.log_x {
            out.push_str(" log-x=\"true\"");
        }
        if self.log_y {
            out.push_str(" log-y=\"true\"");
        }
        if self.equal_scale {
            out.push_str(" equal-scale=\"true\"");
        }
        if self.markers {
            out.push_str(" markers=\"true\"");
        }
        if !self.show_legend {
            out.push_str(" legend=\"false\"");
        }
        if let Some(v) = self.x_min {
            out.push_str(&format!(" x-min=\"{v}\""));
        }
        if let Some(v) = self.x_max {
            out.push_str(&format!(" x-max=\"{v}\""));
        }
        if let Some(v) = self.y_min {
            out.push_str(&format!(" y-min=\"{v}\""));
        }
        if let Some(v) = self.y_max {
            out.push_str(&format!(" y-max=\"{v}\""));
        }
        if !self.x_label.trim().is_empty() {
            out.push_str(&format!(" x-label=\"{}\"", escape(self.x_label.trim())));
        }
        if !self.y_label.trim().is_empty() {
            out.push_str(&format!(" y-label=\"{}\"", escape(self.y_label.trim())));
        }
        if let Some(y2) = &self.y2 {
            out.push_str(if self.y2_enabled {
                " y2=\"true\""
            } else {
                " y2=\"false\""
            });
            if let Some(value) = y2.min {
                out.push_str(&format!(" y2-min=\"{value}\""));
            }
            if let Some(value) = y2.max {
                out.push_str(&format!(" y2-max=\"{value}\""));
            }
            if y2.logarithmic {
                out.push_str(" log-y2=\"true\"");
            }
            if y2.grid {
                out.push_str(" grid-y2=\"true\"");
            }
            if y2.grid_color != SecondaryAxis::DEFAULT_GRID_COLOR {
                let [r, g, b] = y2.grid_color;
                out.push_str(&format!(" grid-y2-color=\"{r:02x}{g:02x}{b:02x}\""));
            }
            if y2.show_markers {
                out.push_str(" show-markers-y2=\"true\"");
            }
            for (i, value) in y2.marker_values.iter().enumerate() {
                if let Some(value) = value.filter(|v| v.is_finite()) {
                    out.push_str(&format!(" y2-marker-{}=\"{value}\"", i + 1));
                }
            }
            for (slot, expression) in y2.marker_expressions.iter().enumerate() {
                if !expression.is_empty() {
                    out.push_str(&format!(
                        " y2-marker-expr-{}=\"{}\"",
                        slot + 1,
                        escape(expression)
                    ));
                }
            }
            if y2.marker_color != SecondaryAxis::DEFAULT_MARKER_COLOR {
                let [r, g, b] = y2.marker_color;
                out.push_str(&format!(" y2-marker-color=\"{r:02x}{g:02x}{b:02x}\""));
            }
            if !y2.numbers {
                out.push_str(" numbers-y2=\"false\"");
            }
            if y2.divisions != 4 {
                out.push_str(&format!(" divisions-y2=\"{}\"", y2.divisions.clamp(1, 20)));
            }
            if !y2.label.trim().is_empty() {
                out.push_str(&format!(" y2-label=\"{}\"", escape(y2.label.trim())));
            }
        }
        self.appearance.xml_attrs(&mut out);
        out
    }

    fn from_node(node: Xml<'_, '_>) -> Self {
        let opt_f64 = |attr| {
            node.attribute(attr)
                .and_then(|s| s.parse::<f64>().ok())
                .filter(|v| v.is_finite())
        };
        let y2_enabled = node.attribute("y2") == Some("true");
        let color = |attr, default| {
            node.attribute(attr)
                .filter(|text| text.len() == 6 && text.bytes().all(|b| b.is_ascii_hexdigit()))
                .and_then(|text| u32::from_str_radix(text, 16).ok())
                .map_or(default, |rgb| {
                    [(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8]
                })
        };
        Self {
            log_x: node.attribute("log-x") == Some("true"),
            log_y: node.attribute("log-y") == Some("true"),
            equal_scale: node.attribute("equal-scale") == Some("true"),
            markers: node.attribute("markers") == Some("true"),
            show_legend: node.attribute("legend") != Some("false"),
            x_min: opt_f64("x-min"),
            x_max: opt_f64("x-max"),
            y_min: opt_f64("y-min"),
            y_max: opt_f64("y-max"),
            x_label: node.attribute("x-label").unwrap_or_default().into(),
            y_label: node.attribute("y-label").unwrap_or_default().into(),
            y2_enabled,
            polar_degrees: node.attribute("polar-degrees") == Some("true"),
            polar_clockwise: node.attribute("polar-clockwise") == Some("true"),
            axis_markers: [
                ["x-marker-1", "x-marker-2"],
                ["y-marker-1", "y-marker-2"],
                ["radius-marker-1", "radius-marker-2"],
            ]
            .map(|axis| axis.map(opt_f64)),
            y2: matches!(node.attribute("y2"), Some("true" | "false")).then(|| SecondaryAxis {
                min: opt_f64("y2-min"),
                max: opt_f64("y2-max"),
                logarithmic: node.attribute("log-y2") == Some("true"),
                grid: node.attribute("grid-y2") == Some("true"),
                grid_color: color("grid-y2-color", SecondaryAxis::DEFAULT_GRID_COLOR),
                show_markers: node.attribute("show-markers-y2") == Some("true"),
                marker_values: [opt_f64("y2-marker-1"), opt_f64("y2-marker-2")],
                marker_expressions: [1, 2].map(|slot| {
                    node.attribute(format!("y2-marker-expr-{slot}").as_str())
                        .unwrap_or_default()
                        .into()
                }),
                marker_color: color("y2-marker-color", SecondaryAxis::DEFAULT_MARKER_COLOR),
                numbers: node.attribute("numbers-y2") != Some("false"),
                divisions: node
                    .attribute("divisions-y2")
                    .and_then(|text| text.parse::<u8>().ok())
                    .unwrap_or(4)
                    .clamp(1, 20),
                label: node.attribute("y2-label").unwrap_or_default().into(),
            }),
            appearance: ChartAppearance::from_node(node),
            error_margins: Default::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ChartSpec {
    Function {
        expression: String,
        from: f64,
        to: f64,
    },
    Vectors {
        x: String,
        y: String,
    },
    Parametric {
        x_expr: String,
        y_expr: String,
        from: f64,
        to: f64,
    },
    Polar {
        expression: String,
        from: f64,
        to: f64,
    },
}

impl ChartSpec {
    pub fn title(&self) -> String {
        match self {
            Self::Function { expression, .. } => expression.clone(),
            Self::Vectors { x, y } => format!("{y} от {x}"),
            Self::Parametric { x_expr, y_expr, .. } => format!("({x_expr}; {y_expr})"),
            Self::Polar { expression, .. } => format!("r(θ) = {expression}"),
        }
    }

    pub fn is_polar(&self) -> bool {
        matches!(self, Self::Polar { .. })
    }

    fn xml_with_options(&self, id: &str, options: &ChartOptions) -> String {
        let properties = match self {
            Self::Function {
                expression,
                from,
                to,
            } => format!(
                "mode=\"function\" expression=\"{}\" from=\"{from}\" to=\"{to}\"",
                escape(expression)
            ),
            Self::Vectors { x, y } => {
                format!("mode=\"vectors\" x=\"{}\" y=\"{}\"", escape(x), escape(y))
            }
            Self::Parametric {
                x_expr,
                y_expr,
                from,
                to,
            } => format!(
                "mode=\"parametric\" x-expr=\"{}\" y-expr=\"{}\" from=\"{from}\" to=\"{to}\"",
                escape(x_expr),
                escape(y_expr)
            ),
            Self::Polar {
                expression,
                from,
                to,
            } => format!(
                "mode=\"polar\" expression=\"{}\" from=\"{from}\" to=\"{to}\"",
                escape(expression)
            ),
        };
        let extra = options.xml_attrs();
        format!("<ls:chart xmlns:ls=\"{LIST_NS}\" region=\"{id}\" {properties}{extra}/>")
    }

    fn xml(&self, id: &str) -> String {
        self.xml_with_options(id, &ChartOptions::default())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plot3dMode {
    Surface,
    Contour,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Plot3dSource {
    Function {
        expression: String,
        x_from: f64,
        x_to: f64,
        y_from: f64,
        y_to: f64,
    },
    Matrix {
        name: String,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Plot3dSpec {
    pub mode: Plot3dMode,
    pub source: Plot3dSource,
    pub yaw_deg: f32,
    pub pitch_deg: f32,
    pub grid: usize,
}

impl Plot3dSpec {
    pub fn default_surface() -> Self {
        Self {
            mode: Plot3dMode::Surface,
            source: Plot3dSource::Function {
                expression: "sin(x) * cos(y)".into(),
                x_from: -3.14,
                x_to: 3.14,
                y_from: -3.14,
                y_to: 3.14,
            },
            yaw_deg: 38.0,
            pitch_deg: 30.0,
            grid: 18,
        }
    }

    pub fn default_contour() -> Self {
        Self {
            mode: Plot3dMode::Contour,
            source: Plot3dSource::Function {
                expression: "x^2 - y^2".into(),
                x_from: -3.0,
                x_to: 3.0,
                y_from: -3.0,
                y_to: 3.0,
            },
            yaw_deg: 38.0,
            pitch_deg: 30.0,
            grid: 22,
        }
    }

    pub fn title(&self) -> String {
        let prefix = match self.mode {
            Plot3dMode::Surface => "3D: ",
            Plot3dMode::Contour => "Контуры: ",
        };
        match &self.source {
            Plot3dSource::Function { expression, .. } => format!("{prefix}{expression}"),
            Plot3dSource::Matrix { name } => format!("{prefix}{name}"),
        }
    }

    fn xml(&self, id: &str) -> String {
        let mode = match self.mode {
            Plot3dMode::Surface => "surface",
            Plot3dMode::Contour => "contour",
        };
        let yaw = self.yaw_deg.clamp(-360.0, 360.0);
        let pitch = self.pitch_deg.clamp(-85.0, 85.0);
        let grid = self.grid.clamp(6, 40);
        let body = match &self.source {
            Plot3dSource::Function {
                expression,
                x_from,
                x_to,
                y_from,
                y_to,
            } => format!(
                "source=\"function\" expression=\"{}\" x-from=\"{x_from}\" x-to=\"{x_to}\" y-from=\"{y_from}\" y-to=\"{y_to}\"",
                escape(expression)
            ),
            Plot3dSource::Matrix { name } => {
                format!("source=\"matrix\" matrix=\"{}\"", escape(name))
            }
        };
        format!(
            "<ls:plot3d xmlns:ls=\"{LIST_NS}\" region=\"{id}\" mode=\"{mode}\" {body} yaw=\"{yaw}\" pitch=\"{pitch}\" grid=\"{grid}\"/>"
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AreaDisplay {
    pub show_border: bool,
    pub show_icon: bool,
    pub show_title: bool,
}

impl Default for AreaDisplay {
    fn default() -> Self {
        Self {
            show_border: true,
            show_icon: true,
            show_title: true,
        }
    }
}

impl AreaDisplay {
    fn from_xml(node: Xml<'_, '_>) -> Self {
        Self {
            show_border: node.attribute("show-border") != Some("false"),
            show_icon: node.attribute("show-icon") != Some("false"),
            show_title: node.attribute("show-title") != Some("false"),
        }
    }

    fn write_to_tag(self, mut tag: String) -> String {
        for (attribute, visible) in [
            ("show-border", self.show_border),
            ("show-icon", self.show_icon),
            ("show-title", self.show_title),
        ] {
            tag = set_xml_attr(&tag, attribute, if visible { "true" } else { "false" });
        }
        tag
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AreaSpec {
    pub id: String,
    pub title: String,
    pub top: f32,
    pub bottom: f32,
    pub collapsed: bool,
    pub locked: bool,
    pub allow_locked_toggle: bool,
    pub display: AreaDisplay,
    password_verifier: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AreaLockOptions {
    pub collapse: bool,
    pub allow_toggle: bool,
}

impl AreaSpec {
    pub fn contains_top(&self, top: f32) -> bool {
        (self.top..=self.bottom).contains(&top)
    }

    pub fn intersects_band(&self, top: f32, bottom: f32) -> bool {
        self.top <= bottom && self.bottom >= top
    }

    pub fn can_toggle(&self) -> bool {
        !self.locked || self.allow_locked_toggle
    }

    pub fn requires_password(&self) -> bool {
        self.locked && self.password_verifier.is_some()
    }

    fn xml(&self) -> String {
        let tag = format!(
            "<ls:area xmlns:ls=\"{LIST_NS}\" id=\"{}\" title=\"{}\" top=\"{}\" bottom=\"{}\" collapsed=\"{}\"/>",
            escape(&self.id),
            escape(self.title.trim()),
            self.top.clamp(0., 1_000_000.),
            self.bottom.clamp(0., 1_000_000.),
            if self.collapsed { "true" } else { "false" }
        );
        let tag = if self.locked {
            set_xml_attr(&tag, "locked", "true")
        } else {
            tag
        };
        let tag = if self.locked && self.allow_locked_toggle {
            set_xml_attr(&tag, "allow-toggle", "true")
        } else {
            tag
        };
        let tag = match &self.password_verifier {
            Some(verifier) if self.locked => set_xml_attr(&tag, "lock-verifier", verifier),
            _ => tag,
        };
        if self.display == AreaDisplay::default() {
            tag
        } else {
            self.display.write_to_tag(tag)
        }
    }
}

const AREA_LOCKED: &str = "Область заблокирована. Разблокируйте её через меню заголовка.";

pub fn require_unlocked_position(areas: &[AreaSpec], top: f32) -> Calc<()> {
    if areas
        .iter()
        .any(|area| area.locked && area.contains_top(top))
    {
        return Err(AREA_LOCKED.into());
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImageSpec {
    pub name: String,
    pub mime: String,
    pub width: u32,
    pub height: u32,
    pub data_base64: String,
}

impl ImageSpec {
    fn xml(&self, id: &str) -> String {
        format!(
            "<ls:image xmlns:ls=\"{LIST_NS}\" region=\"{id}\" name=\"{}\" mime=\"{}\" width=\"{}\" height=\"{}\">{}</ls:image>",
            escape(&self.name),
            escape(&self.mime),
            self.width,
            self.height,
            self.data_base64
        )
    }
}

pub(crate) use crate::sheet::WORKSHEET_EXTENSION_NS as LIST_NS;

fn document(xml: &str) -> Calc<Document<'_>> {
    Document::parse_with_options(
        xml,
        ParsingOptions {
            nodes_limit: 500_000,
            ..Default::default()
        },
    )
    .map_err(|err| err.to_string())
}

pub fn encode_base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = *chunk.get(1).unwrap_or(&0);
        let b2 = *chunk.get(2).unwrap_or(&0);
        out.push(TABLE[(b0 >> 2) as usize] as char);
        out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(b2 & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

pub fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf = 0u32;
    let mut bits = 0u8;
    for b in input.bytes() {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            b' ' | b'\n' | b'\r' | b'\t' => continue,
            _ => return None,
        };
        buf = (buf << 6) | u32::from(val);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xff) as u8);
        }
    }
    Some(out)
}

mod file_properties;
mod native_chart;
pub use file_properties::FileProperties;

fn decode_mathcad_plot_item(
    raw: &[u8],
    gzipped: bool,
) -> Option<(ChartSpec, Option<ChartOptions>)> {
    let decoded = if gzipped {
        use std::io::Read;
        let mut bytes = Vec::new();
        flate2::read::MultiGzDecoder::new(raw)
            .take(2 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        bytes
    } else {
        raw.to_vec()
    };
    if decoded.len() > 2 * 1024 * 1024 {
        return None;
    }
    if let Some((spec, options)) = native_chart::decode(&decoded) {
        return Some((spec, Some(options)));
    }
    legacy_mathcad_plot(&decoded).map(|spec| (spec, None))
}

fn legacy_mathcad_plot(decoded: &[u8]) -> Option<ChartSpec> {
    let tree_pos = decoded.windows(5).position(|w| w == b"\x04tree")?;
    let mut found: Vec<(usize, String)> = Vec::new();
    let mut pos = tree_pos;
    while pos + 10 <= decoded.len() {
        let Some(rel) = decoded[pos..]
            .windows(4)
            .position(|w| w == [0x02, 0x0f, 0x00, 0x00])
        else {
            break;
        };
        let idx = pos + rel;
        if idx + 10 > decoded.len() {
            break;
        }
        let b8 = decoded[idx + 8] as usize;
        let b9 = decoded[idx + 9];
        if b9 == 2 && (2..=65).contains(&b8) {
            let nchars = b8 - 1;
            let start = idx + 10;
            let end = start + nchars * 2;
            if end <= decoded.len() {
                let words: Vec<u16> = decoded[start..end]
                    .chunks_exact(2)
                    .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                    .collect();
                if let Ok(name) = String::from_utf16(&words) {
                    let trimmed = name.trim();
                    if !trimmed.is_empty()
                        && trimmed
                            .chars()
                            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.'))
                    {
                        found.push((idx, trimmed.to_owned()));
                    }
                }
            }
        }
        pos = idx + 4;
    }
    if found.len() < 2 {
        return None;
    }
    // Split Y-axis traces (first group) from X-axis traces (second group) by the largest byte gap.
    let split = (1..found.len())
        .max_by_key(|&i| found[i].0.saturating_sub(found[i - 1].0))
        .unwrap_or(found.len() / 2);
    let y_names: Vec<&str> = found[..split].iter().map(|(_, s)| s.as_str()).collect();
    let x_names: Vec<&str> = found[split..].iter().map(|(_, s)| s.as_str()).collect();
    if y_names.is_empty() || x_names.is_empty() {
        return None;
    }
    Some(ChartSpec::Vectors {
        x: x_names.join("; "),
        y: y_names.join("; "),
    })
}

type ChartSpecs = std::collections::HashMap<String, ChartSpec>;
type ChartSettings = std::collections::HashMap<String, ChartOptions>;

pub fn charts(xml: &str) -> Calc<ChartSpecs> {
    chart_models(xml).map(|(specs, _)| specs)
}

/// Load chart expressions and settings together so native plot records are decoded once.
pub fn chart_models(xml: &str) -> Calc<(ChartSpecs, ChartSettings)> {
    let doc = document(xml)?;
    let root = doc.root_element();
    let mut result = std::collections::HashMap::new();
    let mut options = std::collections::HashMap::new();
    if let Some(point) = elements(root).find(|&n| named(n, WS, "pointReleaseData")) {
        for node in elements(point).filter(|&n| named(n, LIST_NS, "chart")) {
            let Some(id) = node.attribute("region") else {
                continue;
            };
            options.insert(id.to_owned(), ChartOptions::from_node(node));
            let data = |attr| node.attribute(attr).unwrap_or_default();
            let chart = match data("mode") {
                "function" => {
                    let (Ok(from), Ok(to)) = (data("from").parse(), data("to").parse()) else {
                        continue;
                    };
                    ChartSpec::Function {
                        expression: data("expression").into(),
                        from,
                        to,
                    }
                }
                "vectors" => ChartSpec::Vectors {
                    x: data("x").into(),
                    y: data("y").into(),
                },
                "parametric" => {
                    let (Ok(from), Ok(to)) = (data("from").parse(), data("to").parse()) else {
                        continue;
                    };
                    ChartSpec::Parametric {
                        x_expr: data("x-expr").into(),
                        y_expr: data("y-expr").into(),
                        from,
                        to,
                    }
                }
                "polar" => {
                    let (Ok(from), Ok(to)) = (data("from").parse(), data("to").parse()) else {
                        continue;
                    };
                    ChartSpec::Polar {
                        expression: data("expression").into(),
                        from,
                        to,
                    }
                }
                _ => continue,
            };
            result.insert(id.into(), chart);
        }
    }
    if let (Some(regions), Some(binary)) = (
        elements(root).find(|&n| named(n, WS, "regions")),
        elements(root).find(|&n| named(n, WS, "binaryContent")),
    ) {
        let mut items = std::collections::HashMap::new();
        for item in elements(binary).filter(|&n| named(n, WS, "item")) {
            if let (Some(id), Some(text)) = (item.attribute("item-id"), item.text()) {
                let gzipped = item.attribute("content-encoding") == Some("gzip");
                items.insert(id, (text, gzipped));
            }
        }
        for region in elements(regions).filter(|&n| named(n, WS, "region")) {
            let Some(region_id) = region.attribute("region-id") else {
                continue;
            };
            if result.contains_key(region_id) {
                continue;
            }
            let Some(plot) = elements(region).find(|&n| matches!(kind(n), "plot" | "xyPlot"))
            else {
                continue;
            };
            let Some(item_ref) = plot.attribute("item-idref") else {
                continue;
            };
            let Some(&(encoded, gzipped)) = items.get(item_ref) else {
                continue;
            };
            if let Some(raw) = decode_base64(encoded) {
                if let Some((spec, settings)) = decode_mathcad_plot_item(&raw, gzipped) {
                    result.insert(region_id.into(), spec);
                    if let Some(settings) = settings {
                        options.entry(region_id.into()).or_insert(settings);
                    }
                }
            }
        }
    }
    Ok((result, options))
}

pub fn chart_defaults(xml: &str) -> Calc<Option<ChartOptions>> {
    let doc = document(xml)?;
    let defaults = elements(doc.root_element())
        .find(|&n| named(n, WS, "pointReleaseData"))
        .and_then(|point| elements(point).find(|&n| named(n, LIST_NS, "chartDefaults")))
        .map(ChartOptions::from_node);
    Ok(defaults)
}

pub fn set_chart_defaults(xml: &str, options: &ChartOptions) -> Calc<String> {
    let doc = document(xml)?;
    let root = doc.root_element();
    let mut defaults = options.clone();
    for trace in &mut defaults.appearance.traces {
        trace.y_error.clear();
    }
    let data = format!(
        "<ls:chartDefaults xmlns:ls=\"{LIST_NS}\"{}/>",
        defaults.xml_attrs()
    );
    if let Some(point) = elements(root).find(|&n| named(n, WS, "pointReleaseData")) {
        let update = elements(point)
            .find(|&n| named(n, LIST_NS, "chartDefaults"))
            .map_or_else(
                || append_child(xml, point, &data),
                |node| (node.range(), data.clone()),
            );
        return patch(xml, vec![update]);
    }
    let at = elements(root)
        .next()
        .ok_or("пустой лист XMCD")?
        .range()
        .start;
    patch(
        xml,
        vec![(
            at..at,
            format!("<pointReleaseData xmlns=\"{WS}\">{data}</pointReleaseData>\n  "),
        )],
    )
}

pub fn chart_options(xml: &str) -> Calc<ChartSettings> {
    chart_models(xml).map(|(_, options)| options)
}

pub fn plots3d(xml: &str) -> Calc<std::collections::HashMap<String, Plot3dSpec>> {
    let doc = document(xml)?;
    let mut result = std::collections::HashMap::new();
    let Some(point) = elements(doc.root_element()).find(|&n| named(n, WS, "pointReleaseData"))
    else {
        return Ok(result);
    };
    for node in elements(point).filter(|&n| named(n, LIST_NS, "plot3d")) {
        let Some(id) = node.attribute("region") else {
            continue;
        };
        let mode = match node.attribute("mode") {
            Some("contour") => Plot3dMode::Contour,
            _ => Plot3dMode::Surface,
        };
        let yaw_deg = node
            .attribute("yaw")
            .and_then(|s| s.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .unwrap_or(38.0)
            .clamp(-360.0, 360.0);
        let pitch_deg = node
            .attribute("pitch")
            .and_then(|s| s.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .unwrap_or(30.0)
            .clamp(-85.0, 85.0);
        let grid = node
            .attribute("grid")
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(18)
            .clamp(6, 40);
        let source = match node.attribute("source") {
            Some("matrix") => Plot3dSource::Matrix {
                name: node.attribute("matrix").unwrap_or_default().into(),
            },
            _ => {
                let parse_f = |k: &str, def: f64| {
                    node.attribute(k)
                        .and_then(|s| s.parse::<f64>().ok())
                        .filter(|v| v.is_finite())
                        .unwrap_or(def)
                };
                Plot3dSource::Function {
                    expression: node.attribute("expression").unwrap_or_default().into(),
                    x_from: parse_f("x-from", -3.0),
                    x_to: parse_f("x-to", 3.0),
                    y_from: parse_f("y-from", -3.0),
                    y_to: parse_f("y-to", 3.0),
                }
            }
        };
        result.insert(
            id.into(),
            Plot3dSpec {
                mode,
                source,
                yaw_deg,
                pitch_deg,
                grid,
            },
        );
    }
    Ok(result)
}

pub fn replace_plot3d(xml: &str, id: &str, spec: &Plot3dSpec) -> Calc<String> {
    let doc = document(xml)?;
    let root = doc.root_element();
    require_unlocked_region_by_id(root, id)?;
    let data = spec.xml(id);
    if let Some(point) = elements(root).find(|&n| named(n, WS, "pointReleaseData")) {
        if let Some(node) = elements(point)
            .find(|&n| named(n, LIST_NS, "plot3d") && n.attribute("region") == Some(id))
        {
            return patch(xml, vec![(node.range(), data)]);
        }
        return patch(xml, vec![append_child(xml, point, &data)]);
    }
    let first = elements(root).next().ok_or("пустой лист XMCD")?;
    let at = first.range().start;
    patch(
        xml,
        vec![(
            at..at,
            format!("<pointReleaseData xmlns=\"{WS}\">{data}</pointReleaseData>\n  "),
        )],
    )
}

fn area_nodes<'a, 'input>(root: Xml<'a, 'input>) -> impl Iterator<Item = Xml<'a, 'input>> {
    elements(root)
        .find(|&node| named(node, WS, "pointReleaseData"))
        .into_iter()
        .flat_map(elements)
        .filter(|&node| named(node, LIST_NS, "area"))
}

fn area_bounds(node: Xml<'_, '_>) -> (f32, f32) {
    let top = parse_coord(node, "top").unwrap_or(0.);
    let bottom = parse_coord(node, "bottom").unwrap_or(top + 120.);
    (top, bottom.max(top + 20.))
}

fn area_is_locked(node: Xml<'_, '_>) -> bool {
    node.attribute("locked") == Some("true")
}

fn require_unlocked_xml_position(root: Xml<'_, '_>, top: f32) -> Calc<()> {
    if area_nodes(root).any(|node| {
        let (start, end) = area_bounds(node);
        area_is_locked(node) && (start..=end).contains(&top)
    }) {
        return Err(AREA_LOCKED.into());
    }
    Ok(())
}

pub fn areas(xml: &str) -> Calc<Vec<AreaSpec>> {
    let doc = document(xml)?;
    let mut result = Vec::new();
    for node in area_nodes(doc.root_element()) {
        let Some(id) = node.attribute("id") else {
            continue;
        };
        let (top, bottom) = area_bounds(node);
        result.push(AreaSpec {
            id: id.into(),
            title: node.attribute("title").unwrap_or("Область").into(),
            top,
            bottom,
            collapsed: node.attribute("collapsed") == Some("true"),
            locked: area_is_locked(node),
            allow_locked_toggle: area_is_locked(node)
                && node.attribute("allow-toggle") == Some("true"),
            password_verifier: node
                .attribute("lock-verifier")
                .filter(|value| !value.is_empty())
                .map(str::to_owned),
            display: AreaDisplay::from_xml(node),
        });
    }
    result.sort_by(|a, b| a.top.total_cmp(&b.top));
    Ok(result)
}

pub fn insert_area(xml: &str, title: &str, top: f32, bottom: f32) -> Calc<(String, String)> {
    let title = title.trim();
    if title.is_empty() || title.len() > 200 {
        return Err("укажите название области (до 200 символов)".into());
    }
    if !(top.is_finite() && bottom.is_finite()) || bottom <= top + 10. {
        return Err("нижняя граница области должна быть ниже верхней".into());
    }
    let id = next_area_id(xml)?;
    let spec = AreaSpec {
        id: id.clone(),
        title: title.into(),
        top,
        bottom,
        collapsed: false,
        locked: false,
        allow_locked_toggle: false,
        password_verifier: None,
        display: AreaDisplay::default(),
    };
    Ok((append_area(xml, &spec)?, id))
}

fn next_area_id(xml: &str) -> Calc<String> {
    areas(xml)?
        .iter()
        .filter_map(|area| area.id.parse::<u32>().ok())
        .max()
        .unwrap_or(0)
        .checked_add(1)
        .map(|id| id.to_string())
        .ok_or_else(|| "нет свободного номера области".into())
}

fn append_area(xml: &str, spec: &AreaSpec) -> Calc<String> {
    let doc = document(xml)?;
    let root = doc.root_element();
    let data = spec.xml();
    let point = elements(root).find(|&n| named(n, WS, "pointReleaseData"));
    if let Some(point) = point {
        patch(xml, vec![append_child(xml, point, &data)])
    } else {
        let first = elements(root).next().ok_or("пустой лист XMCD")?;
        let at = first.range().start;
        patch(
            xml,
            vec![(
                at..at,
                format!("<pointReleaseData xmlns=\"{WS}\">{data}</pointReleaseData>\n  "),
            )],
        )
    }
}

pub fn toggle_area(xml: &str, area_id: &str) -> Calc<String> {
    let doc = document(xml)?;
    let node = area_nodes(doc.root_element())
        .find(|node| node.attribute("id") == Some(area_id))
        .ok_or("область не найдена")?;
    if area_is_locked(node) && node.attribute("allow-toggle") != Some("true") {
        return Err(AREA_LOCKED.into());
    }
    let (start, end) = region_open_range(xml, node)?;
    let value = if node.attribute("collapsed") == Some("true") {
        "false"
    } else {
        "true"
    };
    patch(
        xml,
        vec![(
            start..end,
            set_xml_attr(&xml[start..end], "collapsed", value),
        )],
    )
}

pub fn set_area_locked(xml: &str, area_id: &str, locked: bool) -> Calc<String> {
    set_area_lock(xml, area_id, locked.then(AreaLockOptions::default))
}

pub fn set_area_lock(xml: &str, area_id: &str, options: Option<AreaLockOptions>) -> Calc<String> {
    set_area_lock_with_password(xml, area_id, options, "")
}

pub fn set_area_lock_with_password(
    xml: &str,
    area_id: &str,
    options: Option<AreaLockOptions>,
    password: &str,
) -> Calc<String> {
    let doc = document(xml)?;
    let node = area_nodes(doc.root_element())
        .find(|node| node.attribute("id") == Some(area_id))
        .ok_or("область не найдена")?;
    let locked = options.is_some();
    if area_is_locked(node) == locked {
        return Ok(xml.into());
    }
    if password.len() > 1024 {
        return Err("Пароль должен занимать не больше 1024 байт".into());
    }
    let existing = node.attribute("lock-verifier");
    if !locked {
        if let Some(verifier) = existing.filter(|value| !value.is_empty()) {
            verify_area_password(password, verifier)?;
        }
    }
    let (start, end) = region_open_range(xml, node)?;
    let mut tag = set_xml_attr(
        &xml[start..end],
        "locked",
        if locked { "true" } else { "false" },
    );
    if options.is_some_and(|options| options.allow_toggle)
        || node.attribute("allow-toggle").is_some()
    {
        let allow = options.is_some_and(|options| options.allow_toggle);
        tag = set_xml_attr(&tag, "allow-toggle", if allow { "true" } else { "false" });
    }
    if options.is_some_and(|options| options.collapse) {
        tag = set_xml_attr(&tag, "collapsed", "true");
    }
    if locked && !password.is_empty() {
        tag = set_xml_attr(&tag, "lock-verifier", &derive_area_password(password)?);
    } else if existing.is_some() {
        tag = set_xml_attr(&tag, "lock-verifier", "");
    }
    patch(xml, vec![(start..end, tag)])
}

// Version 1 stores 16 random salt bytes followed by a 32-byte derived value.
const AREA_PASSWORD_ROUNDS: std::num::NonZeroU32 = std::num::NonZeroU32::new(600_000).unwrap();
const AREA_PASSWORD_PREFIX: &str = "pbkdf2-sha256-v1:";

fn derive_area_password(password: &str) -> Calc<String> {
    use ring::rand::{SecureRandom, SystemRandom};
    let mut record = [0; 48];
    let (salt, digest) = record.split_at_mut(16);
    SystemRandom::new()
        .fill(salt)
        .map_err(|_| "Не удалось создать случайную соль для пароля")?;
    ring::pbkdf2::derive(
        ring::pbkdf2::PBKDF2_HMAC_SHA256,
        AREA_PASSWORD_ROUNDS,
        salt,
        password.as_bytes(),
        digest,
    );
    Ok(format!("{AREA_PASSWORD_PREFIX}{}", encode_base64(&record)))
}

fn verify_area_password(password: &str, verifier: &str) -> Calc<()> {
    let record = verifier
        .strip_prefix(AREA_PASSWORD_PREFIX)
        .filter(|value| value.len() == 64)
        .and_then(decode_base64)
        .filter(|value| value.len() == 48)
        .ok_or("Неизвестный или повреждённый формат пароля области")?;
    let (salt, digest) = record.split_at(16);
    ring::pbkdf2::verify(
        ring::pbkdf2::PBKDF2_HMAC_SHA256,
        AREA_PASSWORD_ROUNDS,
        salt,
        password.as_bytes(),
        digest,
    )
    .map_err(|_| "Неверный пароль области".into())
}

pub fn update_area(xml: &str, id: &str, title: &str, top: f32, bottom: f32) -> Calc<String> {
    let title = title.trim();
    if title.is_empty()
        || title.chars().count() > 200
        || title.contains(char::is_control)
        || title.contains(['\u{fffe}', '\u{ffff}'])
    {
        return Err("Укажите название области до 200 символов".into());
    }
    if !top.is_finite()
        || !bottom.is_finite()
        || top < 0.
        || bottom - top < 20.
        || bottom > 2_000_000.
    {
        return Err("Границы области должны находиться на листе, высота — от 20".into());
    }
    let doc = document(xml)?;
    let node = area_nodes(doc.root_element())
        .find(|node| node.attribute("id") == Some(id))
        .ok_or("область не найдена")?;
    if area_is_locked(node) {
        return Err(AREA_LOCKED.into());
    }
    let (start, end) = region_open_range(xml, node)?;
    let mut tag = set_xml_attr(&xml[start..end], "title", title);
    tag = set_xml_attr(&tag, "top", &top.to_string());
    tag = set_xml_attr(&tag, "bottom", &bottom.to_string());
    patch(xml, vec![(start..end, tag)])
}

pub fn set_area_display(xml: &str, id: &str, display: AreaDisplay) -> Calc<String> {
    let doc = document(xml)?;
    let node = area_nodes(doc.root_element())
        .find(|node| node.attribute("id") == Some(id))
        .ok_or("область не найдена")?;
    if area_is_locked(node) {
        return Err(AREA_LOCKED.into());
    }
    if AreaDisplay::from_xml(node) == display {
        return Ok(xml.into());
    }
    let (start, end) = region_open_range(xml, node)?;
    let tag = display.write_to_tag(xml[start..end].to_owned());
    patch(xml, vec![(start..end, tag)])
}

pub fn delete_area(xml: &str, area_id: &str) -> Calc<String> {
    let doc = document(xml)?;
    if let Some(node) =
        area_nodes(doc.root_element()).find(|node| node.attribute("id") == Some(area_id))
    {
        if area_is_locked(node) {
            return Err(AREA_LOCKED.into());
        }
        return patch(xml, vec![(node.range(), String::new())]);
    }
    Ok(xml.into())
}

pub fn images(xml: &str) -> Calc<std::collections::HashMap<String, ImageSpec>> {
    let doc = document(xml)?;
    let mut result = std::collections::HashMap::new();
    let Some(point) = elements(doc.root_element()).find(|&n| named(n, WS, "pointReleaseData"))
    else {
        return Ok(result);
    };
    for node in elements(point).filter(|&n| named(n, LIST_NS, "image")) {
        let Some(id) = node.attribute("region") else {
            continue;
        };
        let data = node.text().unwrap_or_default().trim();
        let dimensions = |attribute, fallback| {
            node.attribute(attribute)
                .and_then(|value| value.parse::<u32>().ok())
                .unwrap_or(fallback)
        };
        let (mime, width, height) = decode_base64(data)
            .and_then(|bytes| crate::raster::image_metadata(&bytes))
            .unwrap_or_else(|| {
                (
                    node.attribute("mime").unwrap_or("image/png"),
                    dimensions("width", 280),
                    dimensions("height", 180),
                )
            });
        result.insert(
            id.into(),
            ImageSpec {
                name: node.attribute("name").unwrap_or("Изображение").into(),
                mime: mime.into(),
                width,
                height,
                data_base64: data.into(),
            },
        );
    }
    Ok(result)
}

fn append_child(xml: &str, node: Xml<'_, '_>, child: &str) -> (Range<usize>, String) {
    let range = node.range();
    let old = &xml[range.clone()];
    if let Some(prefix) = old.strip_suffix("/>") {
        let qname = prefix[1..]
            .split(|c: char| c.is_whitespace())
            .next()
            .unwrap_or("regions");
        (range, format!("{prefix}>\n{child}\n</{qname}>"))
    } else {
        let close = range.start + old.rfind("</").expect("XML closing tag");
        (close..close, format!("  {child}\n"))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextStyle {
    Normal,
    Heading1,
    Heading2,
}

impl TextStyle {
    pub fn from_heading_level(level: u8) -> Self {
        match level {
            1 => Self::Heading1,
            2 => Self::Heading2,
            _ => Self::Normal,
        }
    }

    pub fn xmcd_name(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Heading1 => "Heading 1",
            Self::Heading2 => "Heading 2",
        }
    }

    pub fn heading_level(self) -> u8 {
        match self {
            Self::Normal => 0,
            Self::Heading1 => 1,
            Self::Heading2 => 2,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextFont {
    Arial,
    Calibri,
    Cambria,
    Consolas,
    Georgia,
    SegoeUi,
    Tahoma,
    Times,
    Courier,
    Trebuchet,
    Verdana,
}

impl TextFont {
    pub const OPTIONS: [Self; 11] = [
        Self::Arial,
        Self::Calibri,
        Self::Cambria,
        Self::Consolas,
        Self::Courier,
        Self::Georgia,
        Self::SegoeUi,
        Self::Tahoma,
        Self::Times,
        Self::Trebuchet,
        Self::Verdana,
    ];

    pub fn from_name(name: &str) -> Option<Self> {
        Self::OPTIONS
            .into_iter()
            .find(|font| font.name().eq_ignore_ascii_case(name))
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Arial => "Arial",
            Self::Calibri => "Calibri",
            Self::Cambria => "Cambria",
            Self::Consolas => "Consolas",
            Self::Georgia => "Georgia",
            Self::SegoeUi => "Segoe UI",
            Self::Tahoma => "Tahoma",
            Self::Times => "Times New Roman",
            Self::Courier => "Courier New",
            Self::Trebuchet => "Trebuchet MS",
            Self::Verdana => "Verdana",
        }
    }

    pub(crate) fn generic_family(self) -> &'static str {
        match self {
            Self::Cambria | Self::Georgia | Self::Times => "serif",
            Self::Consolas | Self::Courier => "monospace",
            _ => "sans-serif",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextAlignment {
    Left,
    Center,
    Right,
}

impl TextAlignment {
    pub fn name(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Center => "center",
            Self::Right => "right",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextScript {
    Baseline,
    Superscript,
    Subscript,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextFormat {
    pub font: TextFont,
    pub size: u16,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub alignment: TextAlignment,
    pub script: TextScript,
}

impl TextFormat {
    pub fn for_heading(heading: u8) -> Self {
        Self {
            font: TextFont::Arial,
            size: match heading {
                1 => 18,
                2 => 14,
                _ => 10,
            },
            bold: heading != 0,
            italic: false,
            underline: false,
            alignment: TextAlignment::Left,
            script: TextScript::Baseline,
        }
    }
}

const FORMAT_STYLE_SEPARATOR: &str = " (List ";

pub(crate) fn text_heading(style: &str) -> u8 {
    let base = style.split(FORMAT_STYLE_SEPARATOR).next().unwrap_or(style);
    let base = base.to_lowercase();
    if base == "heading 1" || base.contains("title") || base == "заголовок 1" {
        1
    } else if base.starts_with("heading") || base.starts_with("заголовок") {
        2
    } else {
        0
    }
}

fn text_styles<'a, 'input>(root: Xml<'a, 'input>) -> Option<Xml<'a, 'input>> {
    ["settings", "presentation", "textRendering", "textStyles"]
        .into_iter()
        .try_fold(root, |parent, tag| {
            elements(parent).find(|&node| named(node, WS, tag))
        })
}

pub(crate) fn paragraph_list(p: Xml<'_, '_>) -> Option<crate::rich_text::ParagraphList> {
    use crate::rich_text::ParagraphList;
    // Explicit native settings override inherited styles and legacy List extensions.
    let native = match p.attribute("list-style-type") {
        None | Some("inherit") => {
            match p.attribute((LIST_NS, "list")) {
                Some("bulleted") => return Some(ParagraphList::Bulleted),
                Some("numbered") => return Some(ParagraphList::Numbered),
                Some(_) => return None,
                None => {}
            }
            let name = p.attribute("style").unwrap_or("Normal");
            text_styles(p.document().root_element())
                .and_then(|styles| {
                    elements(styles).find(|&node| {
                        named(node, WS, "textStyle") && node.attribute("name") == Some(name)
                    })
                })
                .and_then(|style| elements(style).find(|&node| named(node, WS, "blockAttr")))
                .and_then(|block| block.attribute("list-style-type"))
        }
        value => value,
    };
    match native {
        None | Some("inherit" | "none") => Some(ParagraphList::None),
        Some("disc") => Some(ParagraphList::Bulleted),
        Some("decimal") => Some(ParagraphList::Numbered),
        _ => None,
    }
}

pub(crate) fn paragraph_text_format(p: Xml<'_, '_>) -> Option<TextFormat> {
    let styles = text_styles(p.document().root_element())?;
    let style = p.attribute("style").unwrap_or("Normal");
    let mut format = TextFormat::for_heading(text_heading(style));
    let definition = elements(styles)
        .find(|&node| named(node, WS, "textStyle") && node.attribute("name") == Some(style));
    if definition.is_some_and(|node| node.attribute("base-style").is_some()) {
        return None;
    }
    let inline =
        definition.and_then(|def| elements(def).find(|&node| named(node, WS, "inlineAttr")));
    if let Some(inline) = inline {
        if inline.attribute("line-through") == Some("true")
            || !matches!(
                inline.attribute("vertical-align"),
                None | Some("baseline" | "inherit")
            )
        {
            return None;
        }
        if let Some(name) = inline
            .attribute("font-family")
            .filter(|name| *name != "inherit")
        {
            format.font = TextFont::from_name(name)?;
        }
        if let Some(size) = inline
            .attribute("font-size")
            .filter(|size| *size != "inherit")
        {
            format.size = size
                .parse::<u16>()
                .ok()
                .filter(|size| (6..=72).contains(size))?;
        }
        if let Some(weight) = inline
            .attribute("font-weight")
            .filter(|weight| *weight != "inherit")
        {
            format.bold = weight == "bold";
        }
        format.italic = inline.attribute("font-style") == Some("italic");
        format.underline = inline.attribute("underline") == Some("true");
    }
    let inherited_alignment = definition
        .and_then(|def| elements(def).find(|&node| named(node, WS, "blockAttr")))
        .and_then(|block| block.attribute("text-align"));
    format.alignment = match p
        .attribute("text-align")
        .filter(|align| *align != "inherit")
        .or(inherited_alignment)
    {
        None | Some("left" | "inherit") => TextAlignment::Left,
        Some("center") => TextAlignment::Center,
        Some("right") => TextAlignment::Right,
        _ => return None,
    };
    Some(format)
}

pub(crate) fn region_text_format(text: Xml<'_, '_>) -> Option<TextFormat> {
    if text.attribute((LIST_NS, "inline-math")) == Some("true") {
        return None;
    }
    uniform_text_format(text)
}

fn uniform_text_format(text: Xml<'_, '_>) -> Option<TextFormat> {
    let mut paragraphs = elements(text);
    let first = paragraphs.next()?;
    let style = first.attribute("style").unwrap_or("Normal");
    let read = |p| {
        if !named(p, WS, "p")
            || elements(p).next().is_some()
            || paragraph_list(p)? != crate::rich_text::ParagraphList::None
            || p.attribute("style").unwrap_or("Normal") != style
        {
            return None;
        }
        paragraph_text_format(p)
    };
    let initial = read(first)?;
    paragraphs
        .all(|p| read(p) == Some(initial))
        .then_some(initial)
}

#[derive(Clone, Debug, PartialEq)]
pub struct PageSettings {
    pub header: String,
    pub footer: String,
    pub show_page_numbers: bool,
    pub page_height: f32,
    pub paper: Option<PaperLayout>,
    pub first_page: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PaperSize {
    #[default]
    A4,
    Letter,
}

impl PaperSize {
    pub fn name(self) -> &'static str {
        match self {
            Self::A4 => "A4",
            Self::Letter => "Letter",
        }
    }

    fn dimensions_mm(self) -> (f32, f32) {
        match self {
            Self::A4 => (210., 297.),
            Self::Letter => (215.9, 279.4),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaperLayout {
    pub size: PaperSize,
    pub landscape: bool,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

impl Default for PaperLayout {
    fn default() -> Self {
        Self {
            size: PaperSize::A4,
            landscape: false,
            top: 14.,
            right: 14.,
            bottom: 14.,
            left: 14.,
        }
    }
}

impl PaperLayout {
    pub fn dimensions_mm(self) -> (f32, f32) {
        let (width, height) = self.size.dimensions_mm();
        if self.landscape {
            (height, width)
        } else {
            (width, height)
        }
    }

    pub fn content_points(self) -> (f32, f32) {
        let (width, height) = self.dimensions_mm();
        let points_per_mm = 72. / 25.4;
        (
            (width - self.left - self.right) * points_per_mm,
            (height - self.top - self.bottom) * points_per_mm,
        )
    }
}

impl PageSettings {
    pub fn pagination_height(&self) -> f32 {
        self.paper
            .map_or(self.page_height, |paper| paper.content_points().1)
    }
}

#[derive(Clone, Copy)]
pub enum PageTemplate {
    Engineering,
    Wide,
    Compact,
}

impl PageTemplate {
    pub const ALL: [Self; 3] = [Self::Engineering, Self::Wide, Self::Compact];

    pub fn name(self) -> &'static str {
        match self {
            Self::Engineering => "Инженерный отчёт",
            Self::Wide => "Широкие графики",
            Self::Compact => "Компактная страница",
        }
    }

    pub fn apply(self, target: &mut PageSettings) {
        let paper = match self {
            Self::Engineering => PaperLayout::default(),
            Self::Wide => PaperLayout {
                landscape: true,
                ..PaperLayout::default()
            },
            Self::Compact => PaperLayout {
                top: 10.,
                right: 10.,
                bottom: 10.,
                left: 10.,
                ..PaperLayout::default()
            },
        };
        target.paper = Some(paper);
        target.header = "{title}".into();
        target.footer = match self {
            Self::Engineering => "Инженерный расчёт".into(),
            Self::Wide | Self::Compact => String::new(),
        };
        target.show_page_numbers = true;
    }
}

impl Default for PageSettings {
    fn default() -> Self {
        Self {
            header: String::new(),
            footer: String::new(),
            show_page_numbers: true,
            page_height: 840.0,
            paper: None,
            first_page: 1,
        }
    }
}

pub enum NewRegion<'a> {
    Formula(&'a str),
    Table(&'a str, &'a [String]),
    Text(&'a str),
    StyledText(&'a str, TextStyle),
    Chart(&'a ChartSpec),
    ChartConfigured(&'a ChartSpec, &'a ChartOptions),
    Reference(&'a str),
    PageBreak,
    Plot3d(&'a Plot3dSpec),
    Image(&'a ImageSpec),
}

pub fn insert_region(
    xml: &str,
    left: f32,
    top: f32,
    region: NewRegion<'_>,
) -> Calc<(String, String)> {
    let doc = document(xml)?;
    let root = doc.root_element();
    let container = elements(root)
        .find(|&node| named(node, WS, "regions"))
        .ok_or("лист без блока regions")?;
    let last_id = elements(container)
        .filter_map(|n| n.attribute("region-id"))
        .filter_map(|id| id.parse::<u32>().ok())
        .max()
        .unwrap_or(0);
    let id = last_id
        .checked_add(1)
        .ok_or("нет свободного номера региона")?
        .to_string();
    if !(left.is_finite() && top.is_finite()) {
        return Err("неверная позиция на листе".into());
    }
    let left = left.clamp(0., 1_000_000.);
    let top = top.clamp(0., 1_000_000.);
    require_unlocked_xml_position(root, top)?;
    let mut extras = Vec::new();
    let header_comment = match &region {
        NewRegion::Table(_, headers) => table_header_comment(&table_header_record(headers)),
        _ => String::new(),
    };
    let (content, width, height) = match region {
        NewRegion::Formula(text) | NewRegion::Table(text, _) => {
            let (statement, size) =
                FormulaSource::default().replacement_with_matrix_size(xml, text)?;
            let (width, height) = size.unwrap_or_default();
            (
                format!("<math>{statement}</math>"),
                width.max(350),
                height.max(34),
            )
        }
        NewRegion::Text(text) => {
            if text.trim().is_empty() || text.len() > 24_000 {
                return Err("введите текст до 24 000 байт".into());
            }
            let style = root
                .descendants()
                .find(|&node| named(node, WS, "textStyle"))
                .and_then(|node| node.attribute("name"))
                .map(escape)
                .unwrap_or_else(|| "Normal".into());
            let paragraphs = text
                .lines()
                .map(|line| format!("<p style=\"{style}\">{}</p>", escape(line)))
                .collect::<String>();
            (
                format!("<text>{paragraphs}</text>"),
                480,
                (28 + 19 * (text.lines().count().saturating_sub(1))).min(360),
            )
        }
        NewRegion::Chart(chart) => {
            let data = chart.xml(&id);
            if let Some(node) = elements(root).find(|&n| named(n, WS, "pointReleaseData")) {
                extras.push(append_child(xml, node, &data));
            } else if let Some(first) = elements(root).next() {
                let at = first.range().start;
                extras.push((
                    at..at,
                    format!("<pointReleaseData xmlns=\"{WS}\">{data}</pointReleaseData>\n  "),
                ));
            }
            ("<plot disable-calc=\"true\"/>".into(), 480, 300)
        }
        NewRegion::ChartConfigured(chart, options) => {
            let data = chart.xml_with_options(&id, options);
            if let Some(node) = elements(root).find(|&n| named(n, WS, "pointReleaseData")) {
                extras.push(append_child(xml, node, &data));
            } else if let Some(first) = elements(root).next() {
                let at = first.range().start;
                extras.push((
                    at..at,
                    format!("<pointReleaseData xmlns=\"{WS}\">{data}</pointReleaseData>\n  "),
                ));
            }
            ("<plot disable-calc=\"true\"/>".into(), 480, 300)
        }
        NewRegion::Reference(href) => {
            let href = href.trim();
            if href.is_empty() || href.len() > 2048 {
                return Err("укажите путь к подключаемому файлу XMCD".into());
            }
            (format!("<reference href=\"{}\"/>", escape(href)), 440, 26)
        }
        NewRegion::StyledText(text, style) => {
            if text.trim().is_empty() || text.len() > 24_000 {
                return Err("введите текст до 24 000 байт".into());
            }
            let style_name = style.xmcd_name();
            let paragraphs = text
                .lines()
                .map(|line| format!("<p style=\"{style_name}\">{}</p>", escape(line)))
                .collect::<String>();
            let line_h = match style {
                TextStyle::Heading1 => 30,
                TextStyle::Heading2 => 24,
                TextStyle::Normal => 19,
            };
            (
                format!("<text>{paragraphs}</text>"),
                480,
                (30 + line_h * (text.lines().count().saturating_sub(1))).min(420),
            )
        }
        NewRegion::PageBreak => ("<pageBreak/>".into(), 560, 18),
        NewRegion::Plot3d(spec) => {
            let data = spec.xml(&id);
            if let Some(node) = elements(root).find(|&n| named(n, WS, "pointReleaseData")) {
                extras.push(append_child(xml, node, &data));
            } else if let Some(first) = elements(root).next() {
                let at = first.range().start;
                extras.push((
                    at..at,
                    format!("<pointReleaseData xmlns=\"{WS}\">{data}</pointReleaseData>\n  "),
                ));
            }
            ("<plot disable-calc=\"true\"/>".into(), 480, 340)
        }
        NewRegion::Image(img) => {
            if img.data_base64.len() > 6 * 1024 * 1024 {
                return Err("изображение слишком большое (лимит ~4 МБ)".into());
            }
            let data = img.xml(&id);
            if let Some(node) = elements(root).find(|&n| named(n, WS, "pointReleaseData")) {
                extras.push(append_child(xml, node, &data));
            } else if let Some(first) = elements(root).next() {
                let at = first.range().start;
                extras.push((
                    at..at,
                    format!("<pointReleaseData xmlns=\"{WS}\">{data}</pointReleaseData>\n  "),
                ));
            }
            let width = img.width.max(1) as f32;
            let height = img.height.max(1) as f32;
            let target = (width.max(80.).min(520.), height.max(60.).min(420.));
            let (w, h) = crate::raster::fit_image_size((img.width, img.height), target);
            (
                "<image/>".into(),
                w.round().max(1.) as usize,
                h.round().max(1.) as usize,
            )
        }
    };
    let align = top + 10.;
    let node = format!("<region xmlns=\"{WS}\" region-id=\"{id}\" left=\"{left}\" top=\"{top}\" align-y=\"{align}\" width=\"{width}\" height=\"{height}\">{content}{header_comment}</region>");
    extras.push(append_child(xml, container, &node));
    Ok((patch(xml, extras)?, id))
}

pub fn replace_chart(xml: &str, id: &str, spec: &ChartSpec) -> Calc<String> {
    replace_chart_with_options(xml, id, spec, &ChartOptions::default())
}

pub fn replace_chart_with_options(
    xml: &str,
    id: &str,
    spec: &ChartSpec,
    options: &ChartOptions,
) -> Calc<String> {
    let doc = document(xml)?;
    let root = doc.root_element();
    require_unlocked_region_by_id(root, id)?;
    let data = spec.xml_with_options(id, options);
    if let Some(point) = elements(root).find(|&n| named(n, WS, "pointReleaseData")) {
        if let Some(node) = elements(point)
            .find(|&n| named(n, LIST_NS, "chart") && n.attribute("region") == Some(id))
        {
            return patch(xml, vec![(node.range(), data)]);
        }
        return patch(xml, vec![append_child(xml, point, &data)]);
    }
    let first = elements(root).next().ok_or("пустой лист XMCD")?;
    let at = first.range().start;
    patch(
        xml,
        vec![(
            at..at,
            format!("<pointReleaseData xmlns=\"{WS}\">{data}</pointReleaseData>\n  "),
        )],
    )
}

fn find_open_tag_end(xml_fragment: &str) -> Option<usize> {
    let mut quote: Option<u8> = None;
    for (i, &b) in xml_fragment.as_bytes().iter().enumerate() {
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == b'>' {
            return Some(i + 1);
        }
    }
    None
}

fn set_xml_attr(open_tag: &str, attr: &str, value: &str) -> String {
    let value = escape(value)
        .replace('\t', "&#9;")
        .replace('\r', "&#13;")
        .replace('\n', "&#10;");
    let bytes = open_tag.as_bytes();
    let mut i = 0;
    // Skip "<tagName"
    while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' && bytes[i] != b'/'
    {
        i += 1;
    }
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] == b'>' || bytes[i] == b'/' {
            break;
        }
        let name_start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'>'
            && bytes[i] != b'/'
        {
            i += 1;
        }
        let name = &open_tag[name_start..i];
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || (bytes[i] != b'"' && bytes[i] != b'\'') {
            break;
        }
        let q = bytes[i];
        i += 1;
        let val_start = i;
        while i < bytes.len() && bytes[i] != q {
            i += 1;
        }
        let val_end = i;
        if i < bytes.len() {
            i += 1;
        }
        if name == attr {
            let mut out = String::with_capacity(open_tag.len() + value.len());
            out.push_str(&open_tag[..val_start]);
            if q == b'\'' {
                out.push_str(&value.replace('\'', "&apos;"));
            } else {
                out.push_str(&value);
            }
            out.push_str(&open_tag[val_end..]);
            return out;
        }
    }
    let insert_at = if open_tag.ends_with("/>") {
        open_tag.len() - 2
    } else if open_tag.ends_with('>') {
        open_tag.len() - 1
    } else {
        open_tag.len()
    };
    let mut out = String::with_capacity(open_tag.len() + attr.len() + value.len() + 4);
    out.push_str(&open_tag[..insert_at]);
    out.push(' ');
    out.push_str(attr);
    out.push_str("=\"");
    out.push_str(&value);
    out.push('"');
    out.push_str(&open_tag[insert_at..]);
    out
}

pub fn set_region_properties(
    xml: &str,
    id: &str,
    properties: &crate::presentation::RegionProperties,
) -> Calc<String> {
    set_region_properties_many(xml, [(id, properties)])
}

pub fn set_region_properties_many<'a>(
    xml: &str,
    updates: impl IntoIterator<Item = (&'a str, &'a crate::presentation::RegionProperties)>,
) -> Calc<String> {
    let doc = document(xml)?;
    let container = elements(doc.root_element())
        .find(|&node| named(node, WS, "regions"))
        .ok_or("лист без блока regions")?;
    let mut ids = std::collections::HashMap::new();
    for node in elements(container).filter(|&node| named(node, WS, "region")) {
        if let Some(id) = node.attribute("region-id") {
            ids.entry(id)
                .and_modify(|node| *node = None)
                .or_insert(Some(node));
        }
    }
    let mut edits = Vec::new();
    for (id, properties) in updates {
        let region = ids
            .get(id)
            .copied()
            .flatten()
            .ok_or_else(|| format!("Регион #{id} отсутствует или его номер неоднозначен"))?;
        let previous = crate::presentation::RegionProperties::read(region);
        if *properties == previous {
            continue;
        }
        require_unlocked_xml_position(
            doc.root_element(),
            parse_coord(region, "top").unwrap_or(0.),
        )?;
        if properties.link != previous.link
            && !properties.link.is_empty()
            && (properties.link == id
                || !ids
                    .get(properties.link.as_str())
                    .is_some_and(Option::is_some))
        {
            return Err("Для ссылки укажите номер другого региона на этом листе".into());
        }
        edits.push(region_property_edit(xml, region, &previous, properties)?);
    }
    patch(xml, edits)
}

fn region_open_range(xml: &str, region: Xml<'_, '_>) -> Calc<(usize, usize)> {
    let range = region.range();
    let end = range.start + find_open_tag_end(&xml[range.clone()]).ok_or("неверный тег региона")?;
    Ok((range.start, end))
}

fn require_unprotected(region: Xml<'_, '_>) -> Calc<()> {
    if crate::presentation::region_is_protected(region) {
        return Err(format!(
            "Регион #{} защищён. Снимите защиту в свойствах региона.",
            region.attribute("region-id").unwrap_or("?")
        ));
    }
    require_unlocked_xml_position(
        region.document().root_element(),
        parse_coord(region, "top").unwrap_or(0.),
    )
}

fn require_unlocked_region_by_id(root: Xml<'_, '_>, id: &str) -> Calc<()> {
    if let Some(region) = elements(root)
        .find(|&node| named(node, WS, "regions"))
        .and_then(|container| {
            elements(container)
                .find(|&node| named(node, WS, "region") && node.attribute("region-id") == Some(id))
        })
    {
        require_unlocked_xml_position(root, parse_coord(region, "top").unwrap_or(0.))?;
    }
    Ok(())
}

fn table_header_record(headers: &[String]) -> String {
    crate::data_io::csv_header_record(headers, ',')
}

fn table_header_node<'a, 'input>(region: Xml<'a, 'input>) -> Option<Xml<'a, 'input>> {
    region.children().find(|node| {
        node.is_comment()
            && node
                .text()
                .is_some_and(|comment| comment.starts_with(TABLE_HEADER_COMMENT))
    })
}

fn table_header_comment(record: &str) -> String {
    if record.is_empty() {
        return String::new();
    }
    // Keep the math element first for Mathcad's region reader. Base64 keeps
    // arbitrary CSV headers safe in a comment, including text containing "--".
    format!(
        "<!--{TABLE_HEADER_COMMENT}{}-->",
        encode_base64(record.as_bytes())
    )
}

pub(crate) fn table_headers(region: Xml<'_, '_>) -> Vec<String> {
    let record = table_header_node(region)
        .and_then(|node| node.text()?.strip_prefix(TABLE_HEADER_COMMENT))
        .and_then(decode_base64)
        .and_then(|bytes| String::from_utf8(bytes).ok());
    crate::data_io::read_table_headers(
        record
            .as_deref()
            .or_else(|| region.attribute((LIST_NS, "table-headers")))
            .unwrap_or_default(),
    )
}

pub fn set_table_headers(xml: &str, id: &str, headers: &[String]) -> Calc<String> {
    let doc = document(xml)?;
    let region = unique_region(&doc, id)?;
    require_unprotected(region)?;
    let replacement = table_header_comment(&table_header_record(headers));
    let mut edits = Vec::new();
    if let Some(legacy) = region.attribute_node((LIST_NS, "table-headers")) {
        edits.push((legacy.range(), String::new()));
    }
    if let Some(comment) = table_header_node(region) {
        edits.push((comment.range(), replacement));
    } else if !replacement.is_empty() {
        let math = elements(region)
            .find(|&node| named(node, WS, "math"))
            .ok_or("выберите формулу на листе")?;
        let end = math.range().end;
        edits.push((end..end, replacement));
    }
    patch(xml, edits)
}

pub fn set_native_table_values(xml: &str, id: &str, values: &[f64]) -> Calc<String> {
    let doc = document(xml)?;
    let region = unique_region(&doc, id)?;
    require_unprotected(region)?;
    let component = elements(region)
        .find(|&node| crate::native_table::is_input(node))
        .ok_or("выберите входную таблицу Mathcad")?;
    let mut edits = vec![crate::native_table::update(component, values)?];
    if let Some(rendering) = elements(region).find(|&node| named(node, WS, "rendering")) {
        edits.push((rendering.range(), String::new()));
    }
    patch(xml, edits)
}

pub fn set_formula_calculation_disabled(xml: &str, id: &str, disabled: bool) -> Calc<String> {
    let doc = document(xml)?;
    let region = unique_region(&doc, id)?;
    require_unprotected(region)?;
    let math = elements(region)
        .find(|&node| named(node, WS, "math"))
        .ok_or("выберите формулу на листе")?;
    let (start, end) = region_open_range(xml, math)?;
    patch(
        xml,
        vec![(
            start..end,
            set_xml_attr(
                &xml[start..end],
                "disable-calc",
                if disabled { "true" } else { "false" },
            ),
        )],
    )
}

pub fn set_plot_calculation_disabled(xml: &str, id: &str, disabled: bool) -> Calc<String> {
    let doc = document(xml)?;
    let region = unique_region(&doc, id)?;
    require_unprotected(region)?;
    let plot = elements(region)
        .find(|&node| named(node, WS, "plot") || named(node, WS, "xyPlot"))
        .ok_or("выберите график на листе")?;
    let value = if disabled { "true" } else { "false" };
    if plot.attribute("item-idref").is_some()
        && region
            .attribute((LIST_NS, "plot-calculation-disabled"))
            .is_none()
    {
        let (start, end) = region_open_range(xml, plot)?;
        return patch(
            xml,
            vec![(
                start..end,
                set_xml_attr(&xml[start..end], "disable-calc", value),
            )],
        );
    }
    let (start, end) = region_open_range(xml, region)?;
    let opening = set_region_extension(
        xml,
        region,
        &xml[start..end],
        "plot-calculation-disabled",
        value,
    );
    patch(xml, vec![(start..end, opening)])
}

fn unique_region<'a, 'input>(doc: &'a Document<'input>, id: &str) -> Calc<Xml<'a, 'input>> {
    let regions = elements(doc.root_element())
        .find(|&node| named(node, WS, "regions"))
        .ok_or("лист без блока regions")?;
    let mut matching = regions
        .descendants()
        .filter(|&node| named(node, WS, "region") && node.attribute("region-id") == Some(id));
    matching
        .next()
        .filter(|_| matching.next().is_none())
        .ok_or_else(|| format!("Регион #{id} отсутствует или его номер неоднозначен"))
}

pub fn delete_page_break(xml: &str, id: &str) -> Calc<String> {
    let doc = document(xml)?;
    let region = unique_region(&doc, id)?;
    require_unprotected(region)?;
    if !elements(region).any(|node| named(node, WS, "pageBreak")) {
        return Err("выберите ручной разрыв страницы".into());
    }
    if region.parent().and_then(|parent| parent.parent()) == Some(doc.root_element()) {
        return delete_regions(xml, &[id.to_owned()]);
    }
    patch(xml, vec![(region.range(), String::new())])
}

fn set_region_extension(
    xml: &str,
    region: Xml<'_, '_>,
    opening: &str,
    name: &str,
    value: &str,
) -> String {
    if let Some(attribute) = region.attribute_node((LIST_NS, name)) {
        return set_xml_attr(opening, &xml[attribute.range_qname()], value);
    }
    let prefix = region
        .namespaces()
        .find_map(|ns| ns.name().filter(|_| ns.uri() == LIST_NS));
    if let Some(prefix) = prefix {
        return set_xml_attr(opening, &format!("{prefix}:{name}"), value);
    }
    // A previous property in this patch may already have declared this prefix.
    let prefix = (1..)
        .map(|n| format!("list{n}"))
        .find(|prefix| region.lookup_namespace_uri(Some(prefix)).is_none())
        .unwrap();
    let opening = set_xml_attr(opening, &format!("xmlns:{prefix}"), LIST_NS);
    set_xml_attr(&opening, &format!("{prefix}:{name}"), value)
}

fn region_property_edit(
    xml: &str,
    region: Xml<'_, '_>,
    previous: &crate::presentation::RegionProperties,
    properties: &crate::presentation::RegionProperties,
) -> Calc<(Range<usize>, String)> {
    use crate::presentation::region_color_hex;
    let valid_xml = |text: &str| {
        !text.chars().any(|c| {
            (c < ' ' && !matches!(c, '\t' | '\r' | '\n')) || matches!(c, '\u{fffe}' | '\u{ffff}')
        })
    };
    let (start, end) = region_open_range(xml, region)?;
    let mut opening = xml[start..end].to_owned();
    if properties.tag != previous.tag {
        if properties.tag.chars().count() > 120
            || properties.tag.contains(char::is_control)
            || !valid_xml(&properties.tag)
        {
            return Err("Тег должен содержать до 120 символов без управляющих знаков".into());
        }
        opening = set_xml_attr(&opening, "tag", &properties.tag);
    }
    if properties.background != previous.background {
        let color = properties
            .background
            .map_or_else(|| "inherit".into(), region_color_hex);
        opening = set_xml_attr(&opening, "background-color", &color);
    }
    for (name, value, old) in [
        ("show-border", properties.border, previous.border),
        ("show-highlight", properties.highlight, previous.highlight),
        ("is-protected", properties.protected, previous.protected),
    ] {
        if old != value {
            opening = set_xml_attr(&opening, name, if value { "true" } else { "false" });
        }
    }

    if properties.metadata != previous.metadata {
        let mut keys = std::collections::HashSet::new();
        if properties.metadata.chars().count() > 2_000
            || properties
                .metadata
                .lines()
                .filter(|line| !line.trim().is_empty())
                .any(|line| {
                    line.split_once('=').is_none_or(|(key, _)| {
                        let key = key.trim();
                        key.is_empty() || key.contains(char::is_control) || !keys.insert(key)
                    })
                })
        {
            return Err(
                "Укажите до 2000 символов в строках «ключ=значение» с уникальными ключами".into(),
            );
        }
    }
    for (name, value, old) in [
        ("region-note", &properties.note, &previous.note),
        ("region-link", &properties.link, &previous.link),
        ("region-metadata", &properties.metadata, &previous.metadata),
    ] {
        if value != old {
            if value.chars().count() > 2_000 || !valid_xml(value) {
                return Err("Свойство должно содержать до 2000 символов допустимого текста".into());
            }
            opening = set_region_extension(xml, region, &opening, name, value);
        }
    }
    Ok((start..end, opening))
}

fn rewrite_region_open_tag(
    region_xml: &str,
    new_id: Option<&str>,
    old_left: f32,
    old_top: f32,
    old_align_x: Option<f32>,
    old_align_y: Option<f32>,
    new_left: f32,
    new_top: f32,
) -> Calc<String> {
    let end = find_open_tag_end(region_xml).ok_or("некорректный тег region")?;
    let mut tag = region_xml[..end].to_owned();
    if let Some(id) = new_id {
        tag = set_xml_attr(&tag, "region-id", id);
    }
    let left_s = format!("{new_left}");
    let top_s = format!("{new_top}");
    let align_y = old_align_y.map_or(new_top + 10., |ay| new_top + (ay - old_top));
    let align_y_s = format!("{align_y}");
    tag = set_xml_attr(&tag, "left", &left_s);
    tag = set_xml_attr(&tag, "top", &top_s);
    tag = set_xml_attr(&tag, "align-y", &align_y_s);
    if let Some(ax) = old_align_x {
        let align_x = new_left + (ax - old_left);
        tag = set_xml_attr(&tag, "align-x", &format!("{align_x}"));
    }
    Ok(tag + &region_xml[end..])
}

fn parse_coord(node: Xml<'_, '_>, key: &str) -> Option<f32> {
    node.attribute(key)
        .and_then(|s| s.parse::<f32>().ok())
        .filter(|n| n.is_finite())
}

pub const MAX_REGION_COORDINATE: f32 = 1_000_000.;

pub fn move_regions(xml: &str, moves: &[(String, f32, f32)]) -> Calc<String> {
    if moves.is_empty() {
        return Ok(xml.into());
    }
    let mut targets = std::collections::HashMap::with_capacity(moves.len());
    for (id, left, top) in moves {
        if !(left.is_finite() && top.is_finite()) {
            return Err("неверная позиция на листе".into());
        }
        targets.insert(id.as_str(), (*left, *top));
    }
    let doc = document(xml)?;
    let container = elements(doc.root_element())
        .find(|&node| named(node, WS, "regions"))
        .ok_or("лист без блока regions")?;
    let mut edits = Vec::new();
    for node in elements(container).filter(|&n| named(n, WS, "region")) {
        let Some(id) = node.attribute("region-id") else {
            continue;
        };
        let Some(&(new_left, new_top)) = targets.get(id) else {
            continue;
        };
        require_unprotected(node)?;
        require_unlocked_xml_position(
            doc.root_element(),
            new_top.clamp(0., MAX_REGION_COORDINATE),
        )?;
        let range = node.range();
        let region_xml = &xml[range.clone()];
        let open_end = find_open_tag_end(region_xml).ok_or("некорректный тег region")?;
        let old_left = parse_coord(node, "left").unwrap_or(0.);
        let old_top = parse_coord(node, "top").unwrap_or(0.);
        let clamp_changed = |next: f32, old: f32| {
            if next == old {
                old
            } else {
                next.clamp(0., MAX_REGION_COORDINATE)
            }
        };
        let old_align_x = parse_coord(node, "align-x");
        let old_align_y = parse_coord(node, "align-y");
        let updated = rewrite_region_open_tag(
            &region_xml[..open_end],
            None,
            old_left,
            old_top,
            old_align_x,
            old_align_y,
            clamp_changed(new_left, old_left),
            clamp_changed(new_top, old_top),
        )?;
        edits.push((range.start..range.start + open_end, updated));
    }
    patch(xml, edits)
}

pub fn shift_sheet_rows(xml: &str, top: f32, height: f32, insert: bool) -> Calc<String> {
    let bottom = top + height;
    if !top.is_finite() || top < 0. || !bottom.is_finite() || bottom <= top {
        return Err("неверные границы строки листа".into());
    }
    let doc = document(xml)?;
    let root = doc.root_element();
    let regions = elements(root)
        .find(|&node| named(node, WS, "regions"))
        .ok_or("лист без блока regions")?;
    let limit = if insert { top } else { bottom };
    let delta = if insert { height } else { -height };
    let mut edits = Vec::new();
    for node in elements(regions).filter(|&node| named(node, WS, "region")) {
        let old_top = parse_coord(node, "top").unwrap_or(0.);
        let old_bottom = old_top + parse_coord(node, "height").unwrap_or(26.).max(23.);
        if old_top < limit && old_bottom > top {
            return Err(if insert {
                "Проведите строку между регионами"
            } else {
                "В удаляемой полосе есть регион"
            }
            .into());
        }
        if old_top < limit {
            continue;
        }
        require_unprotected(node)?;
        let new_top = old_top + delta;
        if !new_top.is_finite() || new_top > 2_000_000. {
            return Err("регион выйдет за границу листа".into());
        }
        let range = node.range();
        let end =
            range.start + find_open_tag_end(&xml[range.clone()]).ok_or("неверный тег региона")?;
        let opening = set_xml_attr(&xml[range.start..end], "top", &new_top.to_string());
        let opening = if let Some(align_y) = parse_coord(node, "align-y") {
            set_xml_attr(&opening, "align-y", &(align_y + delta).to_string())
        } else {
            opening
        };
        edits.push((range.start..end, opening));
    }
    if let Some(data) = elements(root).find(|&node| named(node, WS, "pointReleaseData")) {
        let remove_band = |y: f32| {
            if y >= bottom {
                y - height
            } else if y > top {
                top
            } else {
                y
            }
        };
        for node in elements(data).filter(|&node| named(node, LIST_NS, "area")) {
            let start = parse_coord(node, "top").unwrap_or(0.);
            let end = parse_coord(node, "bottom")
                .unwrap_or(start + 120.)
                .max(start + 20.);
            let (new_start, new_end) = if insert {
                (
                    start + if start >= top { height } else { 0. },
                    end + if end > top { height } else { 0. },
                )
            } else {
                (remove_band(start), remove_band(end))
            };
            if (new_start, new_end) == (start, end) {
                continue;
            }
            if area_is_locked(node) {
                return Err(AREA_LOCKED.into());
            }
            if new_end - new_start < 20. || !new_end.is_finite() || new_end > 2_000_000. {
                return Err("Измените строку так, чтобы сохранить границы области".into());
            }
            let range = node.range();
            let end = range.start
                + find_open_tag_end(&xml[range.clone()]).ok_or("неверный тег области")?;
            let opening = set_xml_attr(&xml[range.start..end], "top", &new_start.to_string());
            let opening = set_xml_attr(&opening, "bottom", &new_end.to_string());
            edits.push((range.start..end, opening));
        }
    }
    patch(xml, edits)
}

pub fn grow_formula_region(xml: &str, id: &str, width: f32, height: f32) -> Calc<String> {
    set_region_size(xml, id, width, height, true)
}

pub fn resize_region(xml: &str, id: &str, width: f32, height: f32) -> Calc<String> {
    set_region_size(xml, id, width, height, false)
}

fn set_region_size(xml: &str, id: &str, width: f32, height: f32, grow: bool) -> Calc<String> {
    if !width.is_finite() || !height.is_finite() || (!grow && (width <= 0. || height <= 0.)) {
        return Err("неверный размер региона".into());
    }
    let doc = document(xml)?;
    let region = elements(doc.root_element())
        .find(|&node| named(node, WS, "regions"))
        .and_then(|container| {
            elements(container)
                .find(|&node| named(node, WS, "region") && node.attribute("region-id") == Some(id))
        })
        .ok_or("не найден регион на листе")?;
    require_unprotected(region)?;
    let dimension = |name, size: f32| {
        if grow {
            size.ceil().max(parse_coord(region, name).unwrap_or(0.))
        } else {
            size.ceil()
        }
    };
    let width = dimension("width", width);
    let height = dimension("height", height);
    let range = region.range();
    let end = range.start + find_open_tag_end(&xml[range.clone()]).ok_or("неверный тег региона")?;
    let opening = set_xml_attr(&xml[range.start..end], "width", &width.to_string());
    let opening = set_xml_attr(&opening, "height", &height.to_string());
    patch(xml, vec![(range.start..end, opening)])
}

pub fn delete_regions(xml: &str, ids: &[String]) -> Calc<String> {
    if ids.is_empty() {
        return Ok(xml.into());
    }
    let target_ids: std::collections::HashSet<&str> = ids.iter().map(String::as_str).collect();
    let doc = document(xml)?;
    let root = doc.root_element();
    let container = elements(root)
        .find(|&node| named(node, WS, "regions"))
        .ok_or("лист без блока regions")?;
    let mut edits = Vec::new();
    for node in elements(container).filter(|&n| named(n, WS, "region")) {
        if node
            .attribute("region-id")
            .is_some_and(|id| target_ids.contains(id))
        {
            require_unprotected(node)?;
            edits.push((node.range(), String::new()));
        } else if let Some(link) = node.attribute_node((LIST_NS, "region-link")) {
            if target_ids.contains(link.value()) {
                let (start, end) = region_open_range(xml, node)?;
                let opening = set_xml_attr(&xml[start..end], &xml[link.range_qname()], "");
                edits.push((start..end, opening));
            }
        }
    }
    if let Some(point) = elements(root).find(|&n| named(n, WS, "pointReleaseData")) {
        for node in elements(point).filter(|&n| {
            named(n, LIST_NS, "chart") || named(n, LIST_NS, "plot3d") || named(n, LIST_NS, "image")
        }) {
            if node
                .attribute("region")
                .is_some_and(|id| target_ids.contains(id))
            {
                edits.push((node.range(), String::new()));
            }
        }
    }
    patch(xml, edits)
}

#[derive(Clone, Debug)]
pub struct ClipboardRegion {
    pub xml: String,
    source_id: String,
    link: Option<(String, String)>,
    pub rel_left: f32,
    pub rel_top: f32,
    pub old_left: f32,
    pub old_top: f32,
    pub old_align_x: Option<f32>,
    pub old_align_y: Option<f32>,
    pub chart: Option<(ChartSpec, ChartOptions)>,
    pub plot3d: Option<Plot3dSpec>,
    pub image: Option<ImageSpec>,
    text_styles: Vec<(String, String)>,
}

fn portable_matrix_xml(xml: &str, node: Xml<'_, '_>) -> Calc<String> {
    let range = node.range();
    let markup = &xml[range.clone()];
    let relative = |child: Xml<'_, '_>| {
        let child = child.range();
        child.start - range.start..child.end - range.start
    };
    let mut changes = Vec::new();
    if named(node, ML, "matrix") {
        let Ok(cells) = matrix_cells(node) else {
            return Ok(markup.to_owned());
        };
        let cols = node
            .attribute("cols")
            .and_then(|value| value.parse::<usize>().ok())
            .ok_or("неверная матрица")?;
        if !node
            .children()
            .any(|child| child.is_comment() && child.text() == Some(COLUMN_MAJOR_MATRIX))
        {
            let at = find_open_tag_end(markup).ok_or("неверный тег матрицы")?;
            changes.push((at..at, matrix_order_comment()));
        }
        for (slot, cell) in elements(node).zip(column_major_indices(cells.len() / cols, cols)) {
            changes.push((relative(slot), portable_matrix_xml(xml, cells[cell])?));
        }
    } else {
        for matrix in node.descendants().skip(1).filter(|&child| {
            named(child, ML, "matrix")
                && !child
                    .ancestors()
                    .skip(1)
                    .take_while(|&ancestor| ancestor != node)
                    .any(|ancestor| named(ancestor, ML, "matrix"))
        }) {
            changes.push((relative(matrix), portable_matrix_xml(xml, matrix)?));
        }
    }
    patch(markup, changes)
}

fn clipboard_fragment(markup: &str, node: Xml<'_, '_>) -> Calc<String> {
    let end = find_open_tag_end(markup).ok_or("некорректный тег буфера")?;
    let mut opening = markup[..end].to_owned();
    if node.lookup_namespace_uri(None).is_none() {
        opening = set_xml_attr(&opening, "xmlns", "");
    }
    for namespace in node.namespaces() {
        match namespace.name() {
            Some("xml") => {}
            Some(prefix) => {
                opening = set_xml_attr(&opening, &format!("xmlns:{prefix}"), namespace.uri());
            }
            None => opening = set_xml_attr(&opening, "xmlns", namespace.uri()),
        }
    }
    Ok(opening + &markup[end..])
}

pub fn copy_regions(xml: &str, ids: &[String]) -> Calc<Vec<ClipboardRegion>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let target_ids: std::collections::HashSet<&str> = ids.iter().map(String::as_str).collect();
    let doc = document(xml)?;
    let container = elements(doc.root_element())
        .find(|&node| named(node, WS, "regions"))
        .ok_or("лист без блока regions")?;
    let (chart_map, options_map) = chart_models(xml)?;
    let plot3d_map = plots3d(xml)?;
    let image_map = images(xml)?;
    let styles = text_styles(doc.root_element());
    let mut raw = Vec::new();
    for node in elements(container).filter(|&n| named(n, WS, "region")) {
        let Some(id) = node.attribute("region-id") else {
            continue;
        };
        if !target_ids.contains(id) {
            continue;
        }
        let left = parse_coord(node, "left").unwrap_or(0.);
        let top = parse_coord(node, "top").unwrap_or(0.);
        let mut text_styles = Vec::new();
        if let (Some(styles), Some(text)) =
            (styles, elements(node).find(|&part| named(part, WS, "text")))
        {
            let names: std::collections::HashSet<_> = elements(text)
                .filter_map(|p| p.attribute("style"))
                .filter(|name| name.contains(FORMAT_STYLE_SEPARATOR))
                .collect();
            for definition in elements(styles).filter(|&part| named(part, WS, "textStyle")) {
                if let Some(name) = definition
                    .attribute("name")
                    .filter(|name| names.contains(name))
                {
                    text_styles.push((
                        name.to_owned(),
                        clipboard_fragment(&xml[definition.range()], definition)?,
                    ));
                }
            }
        }
        raw.push(ClipboardRegion {
            xml: clipboard_fragment(&portable_matrix_xml(xml, node)?, node)?,
            source_id: id.to_owned(),
            link: node
                .attribute_node((LIST_NS, "region-link"))
                .map(|attr| (xml[attr.range_qname()].to_owned(), attr.value().to_owned())),
            rel_left: left,
            rel_top: top,
            old_left: left,
            old_top: top,
            old_align_x: parse_coord(node, "align-x"),
            old_align_y: parse_coord(node, "align-y"),
            chart: chart_map
                .get(id)
                .cloned()
                .map(|s| (s, options_map.get(id).cloned().unwrap_or_default())),
            plot3d: plot3d_map.get(id).cloned(),
            image: image_map.get(id).cloned(),
            text_styles,
        });
    }
    if raw.is_empty() {
        return Ok(raw);
    }
    let min_left = raw.iter().map(|r| r.old_left).fold(f32::INFINITY, f32::min);
    let min_top = raw.iter().map(|r| r.old_top).fold(f32::INFINITY, f32::min);
    for item in &mut raw {
        item.rel_left -= min_left;
        item.rel_top -= min_top;
    }
    Ok(raw)
}

pub const REGION_CLIPBOARD_HEADER: &str = "List-rs regions v1";

pub fn encode_region_clipboard(items: &[ClipboardRegion]) -> Calc<String> {
    let (xml, _) = paste_regions(crate::BLANK, items, 0., 0.)?;
    if xml.len() > 32 * 1024 * 1024 {
        return Err("Регионы превышают допустимый размер буфера".into());
    }
    Ok(format!("{REGION_CLIPBOARD_HEADER}\n{xml}"))
}

pub fn decode_region_clipboard(text: &str) -> Calc<Vec<ClipboardRegion>> {
    let (header, xml) = text
        .split_once('\n')
        .ok_or("В буфере нет регионов «Листа»")?;
    if header.trim_end_matches('\r') != REGION_CLIPBOARD_HEADER || xml.len() > 32 * 1024 * 1024 {
        return Err("Неверный формат регионов в буфере".into());
    }
    let ids = clipboard_region_ids(xml)?;
    if ids.is_empty() {
        return Err("В буфере нет регионов «Листа»".into());
    }
    copy_regions(xml, &ids)
}

fn clipboard_region_ids(xml: &str) -> Calc<Vec<String>> {
    let doc = document(xml)?;
    let regions = elements(doc.root_element())
        .find(|&node| named(node, WS, "regions"))
        .ok_or("В буфере нет регионов «Листа»")?;
    if regions
        .descendants()
        .any(|node| named(node, WS, "reference") || named(node, WS, "include"))
    {
        return Err("Подключения к файлам вставляются через буфер листа".into());
    }
    Ok(elements(regions)
        .filter(|&node| named(node, WS, "region"))
        .filter_map(|node| node.attribute("region-id").map(str::to_owned))
        .collect())
}

pub const AREA_CLIPBOARD_HEADER: &str = "List-rs area v1";

fn area_members(xml: &str, id: &str) -> Calc<(AreaSpec, Vec<String>)> {
    let list = areas(xml)?;
    let area = list
        .iter()
        .find(|area| area.id == id)
        .ok_or("область не найдена")?;
    if list
        .iter()
        .any(|other| other.id != id && other.intersects_band(area.top, area.bottom))
    {
        return Err("Для переноса выберите область с отдельными границами".into());
    }
    let doc = document(xml)?;
    let container = elements(doc.root_element())
        .find(|&node| named(node, WS, "regions"))
        .ok_or("лист без блока regions")?;
    let ids = elements(container)
        .filter(|&node| named(node, WS, "region"))
        .filter(|&node| area.contains_top(parse_coord(node, "top").unwrap_or(0.)))
        .map(|node| {
            node.attribute("region-id")
                .map(str::to_owned)
                .ok_or_else(|| "Регион области без номера".into())
        })
        .collect::<Calc<Vec<_>>>()?;
    Ok((area.clone(), ids))
}

pub fn encode_area_clipboard(xml: &str, id: &str) -> Calc<String> {
    let (area, members) = area_members(xml, id)?;
    let mut items = copy_regions(xml, &members)?;
    for item in &mut items {
        // Keep vertical positions relative to the header, including empty space.
        item.rel_top = item.old_top - area.top;
    }
    let (staging, _) = paste_regions(crate::BLANK, &items, 0., 0.)?;
    let normalized = AreaSpec {
        id: "1".into(),
        top: 0.,
        bottom: area.bottom - area.top,
        ..area
    };
    if normalized.bottom > MAX_REGION_COORDINATE {
        return Err("Область превышает высоту листа".into());
    }
    let staging = append_area(&staging, &normalized)?;
    clipboard_region_ids(&staging)?;
    if staging.len() > 32 * 1024 * 1024 {
        return Err("Область превышает допустимый размер буфера".into());
    }
    Ok(format!("{AREA_CLIPBOARD_HEADER}\n{staging}"))
}

pub fn cut_area(xml: &str, id: &str) -> Calc<(String, Vec<String>)> {
    let (area, ids) = area_members(xml, id)?;
    if area.locked {
        return Err(AREA_LOCKED.into());
    }
    let xml = delete_area(&delete_regions(xml, &ids)?, id)?;
    Ok((xml, ids))
}

pub fn paste_area_clipboard(xml: &str, text: &str, left: f32, top: f32) -> Calc<(String, String)> {
    let (header, payload) = text
        .split_once('\n')
        .ok_or("В буфере нет области «Листа»")?;
    if header.trim_end_matches('\r') != AREA_CLIPBOARD_HEADER || payload.len() > 32 * 1024 * 1024 {
        return Err("Неверный формат области в буфере".into());
    }
    let mut source = areas(payload)?;
    let [area] = source.as_mut_slice() else {
        return Err("В буфере должна быть одна область".into());
    };
    if area.top != 0. {
        return Err("Неверное начало области в буфере".into());
    }
    let ids = clipboard_region_ids(payload)?;
    let mut items = copy_regions(payload, &ids)?;
    let bottom = top + area.bottom;
    let payload_doc = document(payload)?;
    let payload_regions = elements(payload_doc.root_element())
        .find(|&node| named(node, WS, "regions"))
        .ok_or("В буфере нет регионов «Листа»")?;
    let content_bottom = elements(payload_regions)
        .filter(|&node| named(node, WS, "region"))
        .map(|node| {
            parse_coord(node, "top").unwrap_or(0.)
                + parse_coord(node, "height").unwrap_or(26.).max(23.)
        })
        .fold(area.bottom, f32::max);
    let occupied_bottom = top + content_bottom;
    if !top.is_finite()
        || !(0. ..=MAX_REGION_COORDINATE).contains(&left)
        || top < 0.
        || occupied_bottom > MAX_REGION_COORDINATE
        || items.iter().any(|item| {
            !(0. ..=area.bottom).contains(&item.old_top)
                || left + item.rel_left > MAX_REGION_COORDINATE
        })
    {
        return Err("Область выйдет за границы листа".into());
    }
    let doc = document(xml)?;
    let regions = elements(doc.root_element())
        .find(|&node| named(node, WS, "regions"))
        .ok_or("лист без блока regions")?;
    let occupied = elements(regions)
        .filter(|&node| named(node, WS, "region"))
        .any(|node| {
            let start = parse_coord(node, "top").unwrap_or(0.);
            let end = start + parse_coord(node, "height").unwrap_or(26.).max(23.);
            start <= occupied_bottom && end > top
        });
    if occupied
        || areas(xml)?
            .iter()
            .any(|other| other.intersects_band(top, occupied_bottom))
    {
        return Err("Для вставки области выберите свободную полосу листа".into());
    }
    for item in &mut items {
        item.rel_top = item.old_top;
    }
    let (target, _) = paste_regions(xml, &items, left, top)?;
    area.id = next_area_id(xml)?;
    area.top = top;
    area.bottom = bottom;
    Ok((append_area(&target, area)?, area.id.clone()))
}

pub fn paste_regions(
    xml: &str,
    items: &[ClipboardRegion],
    base_left: f32,
    base_top: f32,
) -> Calc<(String, Vec<String>)> {
    if items.is_empty() {
        return Ok((xml.into(), Vec::new()));
    }
    if !(base_left.is_finite() && base_top.is_finite()) {
        return Err("неверная позиция на листе".into());
    }
    let doc = document(xml)?;
    let root = doc.root_element();
    let container = elements(root)
        .find(|&node| named(node, WS, "regions"))
        .ok_or("лист без блока regions")?;
    let mut next_id = elements(container)
        .filter_map(|n| n.attribute("region-id"))
        .filter_map(|id| id.parse::<u32>().ok())
        .max()
        .unwrap_or(0);
    let new_ids: Vec<_> = (0..items.len())
        .map(|_| {
            next_id = next_id
                .checked_add(1)
                .ok_or("нет свободного номера региона")?;
            Ok::<_, String>(next_id.to_string())
        })
        .collect::<Calc<_>>()?;
    let mut remap = std::collections::HashMap::new();
    for (item, id) in items.iter().zip(&new_ids) {
        remap
            .entry(item.source_id.as_str())
            .and_modify(|id| *id = None)
            .or_insert(Some(id.as_str()));
    }
    let mut region_chunks = Vec::with_capacity(items.len());
    let mut chart_chunks = Vec::new();
    for (item, id) in items.iter().zip(&new_ids) {
        let new_left = (base_left + item.rel_left).clamp(0., 1_000_000.);
        let new_top = (base_top + item.rel_top).clamp(0., 1_000_000.);
        require_unlocked_xml_position(root, new_top)?;
        let mut rewritten = rewrite_region_open_tag(
            &item.xml,
            Some(id),
            item.old_left,
            item.old_top,
            item.old_align_x,
            item.old_align_y,
            new_left,
            new_top,
        )?;
        if let Some((attribute, link)) = &item.link {
            let end = find_open_tag_end(&rewritten).ok_or("некорректный тег региона из буфера")?;
            let replacement = remap.get(link.as_str()).copied().flatten().unwrap_or("");
            let opening = set_xml_attr(&rewritten[..end], attribute, replacement);
            rewritten.replace_range(..end, &opening);
        }
        region_chunks.push(rewritten);
        if let Some((spec, options)) = &item.chart {
            chart_chunks.push(spec.xml_with_options(id, options));
        }
        if let Some(spec3d) = &item.plot3d {
            chart_chunks.push(spec3d.xml(id));
        }
        if let Some(img) = &item.image {
            chart_chunks.push(img.xml(id));
        }
    }
    let mut edits = Vec::new();
    if items.iter().any(|item| !item.text_styles.is_empty()) {
        let styles = text_styles(root).ok_or("на целевом листе нет таблицы текстовых стилей")?;
        let mut names: std::collections::HashSet<_> = elements(styles)
            .filter_map(|style| style.attribute("name"))
            .collect();
        let definitions: Vec<_> = items
            .iter()
            .flat_map(|item| &item.text_styles)
            .filter(|(name, _)| names.insert(name.as_str()))
            .map(|(_, markup)| markup.as_str())
            .collect();
        if !definitions.is_empty() {
            edits.push(append_child(xml, styles, &definitions.join("\n")));
        }
    }
    if !chart_chunks.is_empty() {
        let joined_charts = chart_chunks.join("\n  ");
        if let Some(node) = elements(root).find(|&n| named(n, WS, "pointReleaseData")) {
            edits.push(append_child(xml, node, &joined_charts));
        } else if let Some(first) = elements(root).next() {
            let at = first.range().start;
            edits.push((
                at..at,
                format!("<pointReleaseData xmlns=\"{WS}\">{joined_charts}</pointReleaseData>\n  "),
            ));
        }
    }
    edits.push(append_child(xml, container, &region_chunks.join("\n  ")));
    Ok((patch(xml, edits)?, new_ids))
}

pub fn read_sheet_precision(xml: &str) -> Calc<Option<usize>> {
    let doc = document(xml)?;
    Ok(crate::sheet::stored_result_precision(doc.root_element()))
}

pub enum ResultDisplayEdit {
    Format(Option<crate::ResultFormat>),
    Radix(Option<crate::ResultRadix>),
    RegionPrecision(Option<usize>),
    TrailingZeros(Option<bool>),
    ExponentThreshold(Option<u8>),
    ImaginaryUnit(Option<char>),
    ZeroThreshold(Option<crate::ResultThreshold>),
    ComplexThreshold(Option<crate::ResultThreshold>),
    ExpandNestedArrays(Option<bool>),
    FractionalUnitExponents(Option<bool>),
    FormatUnits(Option<bool>),
    SimplifyUnits(Option<bool>),
}

pub fn result_display_edit(
    xml: &str,
    region_id: Option<&str>,
    change: &ResultDisplayEdit,
) -> Calc<(Range<usize>, String)> {
    let doc = document(xml)?;
    let node = if let Some(id) = region_id {
        let region = unique_region(&doc, id)?;
        require_unprotected(region)?;
        region
    } else {
        doc.root_element()
    };
    let (start, end) = region_open_range(xml, node)?;
    use crate::sheet::{
        RESULT_COMPLEX_THRESHOLD_ATTRIBUTE, RESULT_EXPONENT_ATTRIBUTE, RESULT_FORMAT_ATTRIBUTE,
        RESULT_IMAGINARY_ATTRIBUTE, RESULT_PRECISION_ATTRIBUTE, RESULT_RADIX_ATTRIBUTE,
        RESULT_ZEROS_ATTRIBUTE, RESULT_ZERO_THRESHOLD_ATTRIBUTE,
    };
    let flag = |name, value: Option<bool>| {
        (
            name,
            value.map_or_else(|| "inherit".into(), |flag| flag.to_string()),
        )
    };
    let (attribute, value) = match *change {
        ResultDisplayEdit::Format(format) => (
            RESULT_FORMAT_ATTRIBUTE,
            format.map_or("inherit", crate::ResultFormat::key).into(),
        ),
        ResultDisplayEdit::Radix(radix) => (
            RESULT_RADIX_ATTRIBUTE,
            radix.map_or("inherit", crate::ResultRadix::key).into(),
        ),
        ResultDisplayEdit::RegionPrecision(precision) => {
            if region_id.is_none() || precision.is_some_and(|digits| !(1..=15).contains(&digits)) {
                return Err("Для региона укажите разрядность от 1 до 15".into());
            }
            (
                RESULT_PRECISION_ATTRIBUTE,
                precision.map_or_else(|| "inherit".into(), |digits| digits.to_string()),
            )
        }
        ResultDisplayEdit::TrailingZeros(zeros) => (
            RESULT_ZEROS_ATTRIBUTE,
            zeros.map_or_else(|| "inherit".into(), |value| value.to_string()),
        ),
        ResultDisplayEdit::ExponentThreshold(threshold) => {
            if threshold.is_some_and(|value| value > 15) {
                return Err("Укажите порог от 0 до 15".into());
            }
            (
                RESULT_EXPONENT_ATTRIBUTE,
                threshold.map_or_else(|| "inherit".into(), |value| value.to_string()),
            )
        }
        ResultDisplayEdit::ImaginaryUnit(unit) => {
            if unit.is_some_and(|value| !matches!(value, 'i' | 'j')) {
                return Err("Укажите обозначение i или j".into());
            }
            (
                RESULT_IMAGINARY_ATTRIBUTE,
                unit.map_or_else(|| "inherit".into(), |value| value.to_string()),
            )
        }
        ResultDisplayEdit::ZeroThreshold(value) => (
            RESULT_ZERO_THRESHOLD_ATTRIBUTE,
            result_threshold_key(value)?,
        ),
        ResultDisplayEdit::ComplexThreshold(value) => (
            RESULT_COMPLEX_THRESHOLD_ATTRIBUTE,
            result_threshold_key(value)?,
        ),
        ResultDisplayEdit::ExpandNestedArrays(value) => flag("expand-nested-arrays", value),
        ResultDisplayEdit::FractionalUnitExponents(value) => {
            flag("fractional-unit-exponent", value)
        }
        ResultDisplayEdit::FormatUnits(value) => flag("format-units", value),
        ResultDisplayEdit::SimplifyUnits(value) => flag("simplify-units", value),
    };
    let opening = set_region_extension(xml, node, &xml[start..end], attribute, &value);
    Ok((start..end, opening))
}

fn result_threshold_key(value: Option<crate::ResultThreshold>) -> Calc<String> {
    use crate::ResultThreshold;
    match value {
        None => Ok("inherit".into()),
        Some(ResultThreshold::Off) => Ok("off".into()),
        Some(ResultThreshold::Exponent(value)) if value <= ResultThreshold::MAX_EXPONENT => {
            Ok(value.to_string())
        }
        Some(ResultThreshold::Exponent(_)) => Err(format!(
            "Укажите порог от 0 до {}",
            ResultThreshold::MAX_EXPONENT
        )),
    }
}

pub fn set_sheet_precision(xml: &str, precision: Option<usize>) -> Calc<String> {
    let doc = document(xml)?;
    let root = doc.root_element();
    let tag_xml = precision.map(|p| {
        let p = p.clamp(1, 15);
        format!("<ls:format xmlns:ls=\"{LIST_NS}\" precision=\"{p}\"/>")
    });
    if let Some(point) = elements(root).find(|&n| named(n, WS, "pointReleaseData")) {
        if let Some(existing) = elements(point).find(|&n| named(n, LIST_NS, "format")) {
            return patch(xml, vec![(existing.range(), tag_xml.unwrap_or_default())]);
        }
        if let Some(tag) = tag_xml {
            return patch(xml, vec![append_child(xml, point, &tag)]);
        }
        return Ok(xml.into());
    }
    let Some(tag) = tag_xml else {
        return Ok(xml.into());
    };
    let first = elements(root).next().ok_or("пустой лист XMCD")?;
    let at = first.range().start;
    patch(
        xml,
        vec![(
            at..at,
            format!("<pointReleaseData xmlns=\"{WS}\">{tag}</pointReleaseData>\n  "),
        )],
    )
}

pub fn set_display_unit(xml: &str, region_id: &str, unit_expr: Option<&str>) -> Calc<String> {
    let doc = document(xml)?;
    let container = elements(doc.root_element())
        .find(|&node| named(node, WS, "regions"))
        .ok_or("лист без блока regions")?;
    let region = elements(container)
        .find(|&n| named(n, WS, "region") && n.attribute("region-id") == Some(region_id))
        .ok_or("не найден регион на листе")?;
    require_unlocked_xml_position(doc.root_element(), parse_coord(region, "top").unwrap_or(0.))?;
    let math = elements(region)
        .find(|&n| named(n, WS, "math"))
        .ok_or("единицу вывода можно задать только для формулы")?;
    let mut statement = math;
    loop {
        statement = elements(statement)
            .find(|child| child.tag_name().namespace() == Some(ML))
            .ok_or("регион не содержит формулы math30")?;
        if !named(statement, ML, "provenance") {
            break;
        }
    }
    let unit_tag = match unit_expr.map(str::trim).filter(|s| !s.is_empty()) {
        Some(expr_text) => {
            if expr_text.len() > 256 {
                return Err("выражение единицы слишком длинное".into());
            }
            let mut parser = Parser {
                tokens: tokenize(expr_text)?,
                index: 0,
            };
            let parsed = parser.expr(0, 0)?;
            parser.expect(Token::End)?;
            Some(format!(
                "<ml:unitOverride xmlns:ml=\"{ML}\">{}</ml:unitOverride>",
                parsed.xml()?
            ))
        }
        None => None,
    };
    let target_eval = if named(statement, ML, "define") || named(statement, ML, "globalDefine") {
        let rhs = elements(statement)
            .nth(1)
            .ok_or("некорректное определение")?;
        if named(rhs, ML, "eval") {
            Some(rhs)
        } else {
            // Wrap RHS in <ml:eval> if setting a unit; nothing to do if clearing
            let Some(u_tag) = unit_tag else {
                return Ok(xml.into());
            };
            let rhs_range = rhs.range();
            let rhs_xml = &xml[rhs_range.clone()];
            let wrapped = format!("<ml:eval xmlns:ml=\"{ML}\">{rhs_xml}{u_tag}</ml:eval>");
            return patch(xml, vec![(rhs_range, wrapped)]);
        }
    } else if named(statement, ML, "eval") {
        Some(statement)
    } else {
        let Some(u_tag) = unit_tag else {
            return Ok(xml.into());
        };
        let range = statement.range();
        let inner = &xml[range.clone()];
        let wrapped = format!("<ml:eval xmlns:ml=\"{ML}\">{inner}{u_tag}</ml:eval>");
        return patch(xml, vec![(range, wrapped)]);
    };
    let eval_node = target_eval.expect("eval node");
    if let Some(existing) = elements(eval_node).find(|&n| named(n, ML, "unitOverride")) {
        return patch(xml, vec![(existing.range(), unit_tag.unwrap_or_default())]);
    }
    let Some(u_tag) = unit_tag else {
        return Ok(xml.into());
    };
    patch(xml, vec![append_child(xml, eval_node, &u_tag)])
}

pub fn replace_text_region(
    xml: &str,
    region_id: &str,
    text: &str,
    style: TextStyle,
) -> Calc<String> {
    if text.trim().is_empty() || text.len() > 24_000 {
        return Err("введите текст до 24 000 байт".into());
    }
    let doc = document(xml)?;
    let container = elements(doc.root_element())
        .find(|&node| named(node, WS, "regions"))
        .ok_or("лист без блока regions")?;
    let region = elements(container)
        .find(|&n| named(n, WS, "region") && n.attribute("region-id") == Some(region_id))
        .ok_or("не найден текстовый регион на листе")?;
    require_unprotected(region)?;
    let text_node = elements(region)
        .find(|&n| named(n, WS, "text"))
        .ok_or("выбранный регион не является текстовым")?;
    let previous = elements(text_node)
        .next()
        .and_then(|p| p.attribute("style"));
    let retained_format = previous
        .filter(|name| TextStyle::from_heading_level(text_heading(name)) == style)
        .and_then(|name| uniform_text_format(text_node).map(|format| (name, format)));
    let (style_name, paragraph_attrs) = match retained_format {
        Some((name, format)) => (name, format!(" text-align=\"{}\"", format.alignment.name())),
        None => (style.xmcd_name(), String::new()),
    };
    let paragraphs = text
        .lines()
        .map(|line| {
            format!(
                "<p style=\"{}\"{paragraph_attrs}>{}</p>",
                escape(style_name),
                escape(line)
            )
        })
        .collect::<String>();
    let line_h = match style {
        TextStyle::Heading1 => 30,
        TextStyle::Heading2 => 24,
        TextStyle::Normal => 19,
    };
    let new_height = if let Some((_, format)) = retained_format {
        formatted_text_height(text.lines(), region.attribute("width"), format.size)
    } else {
        (30 + line_h * (text.lines().count().saturating_sub(1))).min(420)
    };
    let region_range = region.range();
    let region_xml = &xml[region_range.clone()];
    let open_end = find_open_tag_end(region_xml).ok_or("некорректный тег region")?;
    let updated_open = set_xml_attr(&region_xml[..open_end], "height", &new_height.to_string());
    let mut text_range = text_node.range();
    let mut new_text = format!("<text>{paragraphs}</text>");
    if let Some((start, end)) = find_open_tag_end(&xml[text_range.clone()])
        .zip(xml[text_range.clone()].rfind("</"))
        .filter(|(start, end)| start <= end)
    {
        text_range = text_range.start + start..text_range.start + end;
        new_text = paragraphs;
    }
    patch(
        xml,
        vec![
            (
                region_range.start..region_range.start + open_end,
                updated_open,
            ),
            (text_range, new_text),
        ],
    )
}

fn formatted_text_height<'a>(
    lines: impl Iterator<Item = &'a str>,
    width: Option<&str>,
    size: u16,
) -> usize {
    let width = width
        .and_then(|value| value.parse::<f32>().ok())
        .filter(|value| value.is_finite() && *value > 0.)
        .unwrap_or(220.);
    let chars = (width / (f32::from(size) * 0.72)).max(1.) as usize;
    let lines: usize = lines
        .map(|line| line.chars().count().max(1).div_ceil(chars))
        .sum();
    (8 + lines * (usize::from(size) * 3 / 2 + 2)).clamp(24, 100_000)
}

pub fn format_text_region(xml: &str, region_id: &str, format: TextFormat) -> Calc<String> {
    if !(6..=72).contains(&format.size) {
        return Err("размер шрифта должен быть от 6 до 72 пунктов".into());
    }
    let doc = document(xml)?;
    let root = doc.root_element();
    let container = elements(root)
        .find(|&node| named(node, WS, "regions"))
        .ok_or("лист без блока regions")?;
    let region = elements(container)
        .find(|&node| named(node, WS, "region") && node.attribute("region-id") == Some(region_id))
        .ok_or("не найден текстовый регион")?;
    require_unprotected(region)?;
    let text = elements(region)
        .find(|&node| named(node, WS, "text"))
        .ok_or("выбранный регион не является текстовым")?;
    let previous = region_text_format(text)
        .ok_or("панель формата доступна для однородного текста без вложенной разметки")?;
    if previous == format {
        return Ok(xml.to_owned());
    }
    let styles = text_styles(root).ok_or("на листе нет таблицы текстовых стилей")?;
    let current_style = elements(text)
        .next()
        .and_then(|p| p.attribute("style"))
        .unwrap_or("Normal");
    let base = current_style
        .split(FORMAT_STYLE_SEPARATOR)
        .next()
        .unwrap_or(current_style);
    let weight = if format.bold { "bold" } else { "normal" };
    let slant = if format.italic { "italic" } else { "normal" };
    let font = format.font.name();
    let size = format.size.to_string();
    let underline = if format.underline { "true" } else { "false" };
    let style_name =
        format!("{base}{FORMAT_STYLE_SEPARATOR}{font} {size} {weight} {slant} {underline})");
    let change_font = TextFormat {
        alignment: previous.alignment,
        ..format
    } != previous;
    let mut changes = Vec::new();
    if change_font
        && !elements(styles).any(|style| {
            named(style, WS, "textStyle") && style.attribute("name") == Some(&style_name)
        })
    {
        let block = elements(styles)
            .find(|&style| {
                named(style, WS, "textStyle") && style.attribute("name") == Some(current_style)
            })
            .and_then(|style| elements(style).find(|&part| named(part, WS, "blockAttr")));
        let mut block_markup = String::from("<blockAttr");
        if let Some(block) = block {
            for attr in block.attributes().filter(|attr| attr.namespace().is_none()) {
                block_markup.push_str(&format!(" {}=\"{}\"", attr.name(), escape(attr.value())));
            }
        }
        block_markup.push_str("/>");
        let definition = format!(
            "<textStyle xmlns=\"{WS}\" name=\"{}\">{block_markup}<inlineAttr font-family=\"{font}\" font-charset=\"0\" font-size=\"{size}\" font-weight=\"{weight}\" font-style=\"{slant}\" underline=\"{underline}\" line-through=\"false\" vertical-align=\"baseline\"/></textStyle>",
            escape(&style_name),
        );
        changes.push(append_child(xml, styles, &definition));
    }
    for paragraph in elements(text) {
        let range = paragraph.range();
        let end = range.start
            + find_open_tag_end(&xml[range.clone()]).ok_or("не найдено начало абзаца")?;
        let opening = &xml[range.start..end];
        let opening = if change_font {
            set_xml_attr(opening, "style", &style_name)
        } else {
            opening.to_owned()
        };
        let opening = set_xml_attr(&opening, "text-align", format.alignment.name());
        changes.push((range.start..end, opening));
    }
    if format.size > previous.size {
        let current = region
            .attribute("height")
            .and_then(|height| height.parse::<f32>().ok())
            .unwrap_or(0.);
        let wanted = formatted_text_height(
            elements(text).map(|p| p.text().unwrap_or_default()),
            region.attribute("width"),
            format.size,
        );
        if wanted as f32 > current {
            let range = region.range();
            let end = range.start
                + find_open_tag_end(&xml[range.clone()]).ok_or("не найдено начало региона")?;
            changes.push((
                range.start..end,
                set_xml_attr(&xml[range.start..end], "height", &wanted.to_string()),
            ));
        }
    }
    patch(xml, changes)
}

pub fn replace_rich_text_region(
    xml: &str,
    region_id: &str,
    rich: &crate::rich_text::RichText,
    style: TextStyle,
) -> Calc<String> {
    let plain = replace_text_region(xml, region_id, &rich.body, style)?;
    let doc = document(&plain)?;
    let root = doc.root_element();
    let region = elements(root)
        .find(|&node| named(node, WS, "regions"))
        .and_then(|regions| {
            elements(regions).find(|&node| {
                named(node, WS, "region") && node.attribute("region-id") == Some(region_id)
            })
        })
        .ok_or("не найден текстовый регион")?;
    let text = elements(region)
        .find(|&node| named(node, WS, "text"))
        .ok_or("не найден текст")?;
    let styles = text_styles(root).ok_or("на листе нет таблицы текстовых стилей")?;
    let mut names: std::collections::HashSet<String> = elements(styles)
        .filter_map(|node| node.attribute("name").map(str::to_owned))
        .collect();
    let mut definitions = String::new();
    let mut paragraphs = String::new();
    let mut largest = 10;
    for paragraph in rich.paragraphs() {
        // The paragraph identifies its role. Its character spans can then set
        // formatting without inheriting a bold heading from the worksheet.
        let base = paragraph.format.style.xmcd_name();
        let style = format!("{base}{FORMAT_STYLE_SEPARATOR}Arial 10 normal normal false)");
        if names.insert(style.clone()) {
            definitions.push_str(&format!(
                r#"<textStyle xmlns="{WS}" name="{}"><blockAttr/><inlineAttr font-family="Arial" font-charset="0" font-size="10" font-weight="normal" font-style="normal" underline="false" line-through="false" vertical-align="baseline"/></textStyle>"#,
                escape(&style),
            ));
        }
        paragraphs.push_str(&format!(
            r#"<p style="{}" text-align="{}" xml:space="preserve""#,
            escape(&style),
            paragraph.format.alignment.name(),
        ));
        if let Some(list) = paragraph.format.list.xml_value() {
            paragraphs.push_str(&format!(r#" list-style-type="{list}""#));
        }
        paragraphs.push('>');
        largest = largest.max(TextFormat::for_heading(paragraph.format.style.heading_level()).size);
        for run in paragraph.runs {
            let format = run.format;
            largest = largest.max(format.size);
            let mut body = escape(run.text);
            for (tag, enabled) in [
                ("u", format.underline),
                ("i", format.italic),
                ("b", format.bold),
            ] {
                if enabled {
                    body = format!("<{tag}>{body}</{tag}>");
                }
            }
            let script = match format.script {
                TextScript::Baseline => "",
                TextScript::Superscript => r#" ls:script="super""#,
                TextScript::Subscript => r#" ls:script="sub""#,
            };
            let href = run.link.map_or_else(String::new, |link| {
                format!(r#" ls:href="{}""#, escape(link.as_str()))
            });
            let namespace = if script.is_empty() && href.is_empty() {
                String::new()
            } else {
                format!(r#" xmlns:ls="{LIST_NS}""#)
            };
            paragraphs.push_str(&format!(
                r#"<f family="{}" charset="0" size="{}"{namespace}{script}{href}>{body}</f>"#,
                format.font.name(),
                format.size,
            ));
        }
        paragraphs.push_str("</p>");
    }
    let range = text.range();
    let markup = &plain[range.clone()];
    let start = range.start + find_open_tag_end(markup).ok_or("не найдено начало текста")?;
    let end = range.start + markup.rfind("</").ok_or("не найден конец текста")?;
    let region_range = region.range();
    let region_end = region_range.start
        + find_open_tag_end(&plain[region_range.clone()]).ok_or("не найдено начало региона")?;
    let height = formatted_text_height(rich.body.split('\n'), region.attribute("width"), largest);
    let region_opening = set_xml_attr(
        &plain[region_range.start..region_end],
        "height",
        &height.to_string(),
    );
    let mut changes = vec![
        (region_range.start..region_end, region_opening),
        (start..end, paragraphs),
    ];
    if let Some(attribute) = text.attribute_node((LIST_NS, "inline-math")) {
        changes.push((attribute.range_value(), rich.inline_math.to_string()));
    } else if rich.inline_math {
        let opening = set_xml_attr(&plain[range.start..start], "xmlns:list", LIST_NS);
        let opening = set_xml_attr(&opening, "list:inline-math", "true");
        changes.push((range.start..start, opening));
    }
    if !definitions.is_empty() {
        changes.push(append_child(&plain, styles, &definitions));
    }
    patch(&plain, changes)
}

pub fn automatic_recalculation(xml: &str) -> Calc<bool> {
    let doc = document(xml)?;
    let child = |node, name| elements(node).find(|&node| named(node, WS, name));
    Ok(child(doc.root_element(), "settings")
        .and_then(|node| child(node, "calculation"))
        .and_then(|node| child(node, "calculationBehavior"))
        .is_none_or(|node| {
            !matches!(
                node.attribute("automatic-recalculation"),
                Some("false" | "0")
            )
        }))
}

pub fn set_automatic_recalculation(xml: &str, automatic: bool) -> Calc<String> {
    let doc = document(xml)?;
    let root = doc.root_element();
    let child = |node, name| elements(node).find(|&node| named(node, WS, name));
    let value = if automatic { "true" } else { "false" };
    let behavior =
        format!("<calculationBehavior xmlns=\"{WS}\" automatic-recalculation=\"{value}\"/>");
    if let Some(settings) = child(root, "settings") {
        if let Some(calculation) = child(settings, "calculation") {
            if let Some(node) = child(calculation, "calculationBehavior") {
                let (start, end) = region_open_range(xml, node)?;
                let opening = set_xml_attr(&xml[start..end], "automatic-recalculation", value);
                return patch(xml, vec![(start..end, opening)]);
            }
            return patch(xml, vec![append_child(xml, calculation, &behavior)]);
        }
        let tag = format!("<calculation xmlns=\"{WS}\">{behavior}</calculation>");
        return patch(xml, vec![append_child(xml, settings, &tag)]);
    }
    let at = child(root, "regions")
        .ok_or("лист без блока regions")?
        .range()
        .start;
    let tag =
        format!("<settings xmlns=\"{WS}\"><calculation>{behavior}</calculation></settings>\n");
    patch(xml, vec![(at..at, tag)])
}

pub fn set_unit_system(xml: &str, system: crate::UnitSystem) -> Calc<String> {
    set_worksheet_attributes(
        xml,
        &["settings", "calculation", "units", "currentUnitSystem"],
        &[("name", system.key()), ("customized", "false")],
    )
}

pub fn set_custom_base_unit(
    xml: &str,
    system: crate::UnitSystem,
    quantity: &str,
    name: &str,
) -> Calc<String> {
    let path = ["settings", "calculation", "units", "currentUnitSystem"];
    let xml = set_worksheet_attributes(
        xml,
        &path,
        &[("name", system.key()), ("customized", "true")],
    )?;
    let doc = document(&xml)?;
    let units = path[..3]
        .iter()
        .try_fold(doc.root_element(), |node, tag| {
            elements(node).find(|&child| named(child, WS, tag))
        })
        .ok_or("лист без блока систем единиц")?;
    let custom = elements(units).find(|&child| named(child, WS, "customUnitSystem"));
    let base = custom.and_then(|node| elements(node).find(|&child| named(child, WS, "baseUnits")));
    let unit = format!(
        "<unit xmlns=\"{WS}\" quantity-name=\"{}\" unit-name=\"{}\"/>",
        escape(quantity),
        escape(name),
    );
    if let Some(base) = base {
        if let Some(previous) = elements(base).find(|&child| {
            named(child, WS, "unit") && child.attribute("quantity-name") == Some(quantity)
        }) {
            return patch(&xml, vec![(previous.range(), unit)]);
        }
        return patch(&xml, vec![append_child(&xml, base, &unit)]);
    }
    let custom_xml = format!(
        "<customUnitSystem xmlns=\"{WS}\" base-unit-system=\"{}\"><baseUnits>{unit}</baseUnits><derivedUnits/></customUnitSystem>",
        system.key()
    );
    match custom {
        Some(previous) => patch(&xml, vec![(previous.range(), custom_xml)]),
        None => patch(&xml, vec![append_child(&xml, units, &custom_xml)]),
    }
}

pub fn set_derivative_notation(xml: &str, partial: bool) -> Calc<String> {
    set_worksheet_attributes(
        xml,
        &["settings", "presentation", "mathRendering", "operators"],
        &[("derivative", if partial { "partial" } else { "derivative" })],
    )
}

fn set_worksheet_attributes(xml: &str, path: &[&str], attrs: &[(&str, &str)]) -> Calc<String> {
    let doc = document(xml)?;
    let root = doc.root_element();
    let mut node = root;
    for (depth, &tag) in path.iter().enumerate() {
        if let Some(child) = elements(node).find(|&child| named(child, WS, tag)) {
            node = child;
            continue;
        }
        let remaining = &path[depth..];
        let mut content = format!("<{} xmlns=\"{WS}\"/>", remaining[remaining.len() - 1]);
        for &(name, value) in attrs {
            content = set_xml_attr(&content, name, value);
        }
        for &parent in remaining[..remaining.len() - 1].iter().rev() {
            content = format!("<{parent} xmlns=\"{WS}\">{content}</{parent}>");
        }
        if node == root {
            let at = elements(root)
                .find(|&child| named(child, WS, "regions"))
                .ok_or("лист без блока regions")?
                .range()
                .start;
            return patch(xml, vec![(at..at, content)]);
        }
        return patch(xml, vec![append_child(xml, node, &content)]);
    }
    let (start, end) = region_open_range(xml, node)?;
    let mut opening = xml[start..end].to_owned();
    for &(name, value) in attrs {
        opening = set_xml_attr(&opening, name, value);
    }
    patch(xml, vec![(start..end, opening)])
}

pub fn read_page_settings(xml: &str) -> Calc<PageSettings> {
    let doc = document(xml)?;
    let Some(point) = elements(doc.root_element()).find(|&n| named(n, WS, "pointReleaseData"))
    else {
        return Ok(PageSettings::default());
    };
    let Some(node) = elements(point).find(|&n| named(n, LIST_NS, "page")) else {
        return Ok(PageSettings::default());
    };
    let page_height = node
        .attribute("page-height")
        .and_then(|s| s.parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(300.0, 2400.0))
        .unwrap_or(840.0);
    let margin = |key| {
        node.attribute(key)
            .and_then(|value| value.parse::<f32>().ok())
            .filter(|value| value.is_finite())
            .map_or(14., |value| value.clamp(0., 45.))
    };
    let paper = match node.attribute("paper") {
        Some("a4" | "letter") => Some(PaperLayout {
            size: if node.attribute("paper") == Some("letter") {
                PaperSize::Letter
            } else {
                PaperSize::A4
            },
            landscape: node.attribute("orientation") == Some("landscape"),
            top: margin("margin-top"),
            right: margin("margin-right"),
            bottom: margin("margin-bottom"),
            left: margin("margin-left"),
        }),
        _ => None,
    };
    Ok(PageSettings {
        header: node.attribute("header").unwrap_or_default().into(),
        footer: node.attribute("footer").unwrap_or_default().into(),
        show_page_numbers: node.attribute("page-numbers") != Some("false"),
        page_height,
        paper,
        first_page: node
            .attribute("first-page")
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(1)
            .clamp(1, 9999),
    })
}

pub fn set_page_settings(xml: &str, settings: &PageSettings) -> Calc<String> {
    let doc = document(xml)?;
    let root = doc.root_element();
    let page_height = settings.page_height.clamp(300.0, 2400.0);
    let paper = settings.paper.map_or_else(String::new, |paper| {
        let margin = |value: f32| if value.is_finite() { value.clamp(0., 45.) } else { 14. };
        let orientation = if paper.landscape { "landscape" } else { "portrait" };
        format!(" paper=\"{}\" orientation=\"{orientation}\" margin-top=\"{}\" margin-right=\"{}\" margin-bottom=\"{}\" margin-left=\"{}\"",
            paper.size.name().to_ascii_lowercase(), margin(paper.top), margin(paper.right),
            margin(paper.bottom), margin(paper.left))
    });
    let tag_xml = format!(
        "<ls:page xmlns:ls=\"{LIST_NS}\" header=\"{}\" footer=\"{}\" page-numbers=\"{}\" page-height=\"{page_height}\" first-page=\"{}\"{paper}/>",
        escape(settings.header.trim()),
        escape(settings.footer.trim()),
        if settings.show_page_numbers { "true" } else { "false" },
        settings.first_page.clamp(1, 9999),
    );
    if let Some(point) = elements(root).find(|&n| named(n, WS, "pointReleaseData")) {
        if let Some(existing) = elements(point).find(|&n| named(n, LIST_NS, "page")) {
            return patch(xml, vec![(existing.range(), tag_xml)]);
        }
        return patch(xml, vec![append_child(xml, point, &tag_xml)]);
    }
    let first = elements(root).next().ok_or("пустой лист XMCD")?;
    let at = first.range().start;
    patch(
        xml,
        vec![(
            at..at,
            format!("<pointReleaseData xmlns=\"{WS}\">{tag_xml}</pointReleaseData>\n  "),
        )],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_headers_survive_copy_and_migrate_from_old_xmcd() {
        let blank = include_str!("../examples/blank.xmcd");
        let headers = vec!["Ось --, \"мм\"\nВремя".into(), "Сигнал".into()];
        let (xml, id) =
            insert_region(blank, 2., 4., NewRegion::Table("Data := [1, 2]", &headers)).unwrap();
        let read_headers = |xml: &str| {
            let doc = document(xml).unwrap();
            table_headers(unique_region(&doc, &id).unwrap())
        };
        assert_eq!(read_headers(&xml), headers);
        assert!(!xml.contains("ls:table-headers="));
        let cleared = set_table_headers(&xml, &id, &[]).unwrap();
        assert!(read_headers(&cleared).is_empty());
        assert_eq!(
            read_headers(&set_table_headers(&cleared, &id, &headers).unwrap()),
            headers
        );

        let legacy = cleared.replace(
            &format!("region-id=\"{id}\""),
            &format!("region-id=\"{id}\" xmlns:ls=\"{LIST_NS}\" ls:table-headers=\"Time,Signal\""),
        );
        assert_eq!(read_headers(&legacy), ["Time", "Signal"]);
        let migrated = export_xml(&legacy, false).unwrap();
        assert!(!migrated.contains("ls:table-headers="));
        assert_eq!(read_headers(&migrated), ["Time", "Signal"]);
        assert_eq!(export_xml(&migrated, false).unwrap(), migrated);
        assert_eq!(
            read_headers(&set_table_headers(&legacy, &id, &headers).unwrap()),
            headers
        );
    }

    #[test]
    fn chart_imports_native_steps_and_marked_stems_on_separate_axes() {
        let xml = include_str!("../fixtures/mathcad15-charts-2d/16-special-runs.xmcd");
        let (specs, settings) = chart_models(xml).unwrap();
        let options = &settings["3"];
        assert_eq!(options.appearance.traces[0].line, ChartLine::Steps);
        assert_eq!(options.appearance.traces[0].color, Some([255, 0, 0]));
        assert!(!options.trace_uses_y2(0, false));
        let stems = &options.appearance.traces[1];
        assert_eq!(stems.line, ChartLine::Stems);
        assert_eq!(stems.marker, ChartMarker::CircleOutline);
        assert_eq!(stems.color, Some([0, 0, 255]));
        assert!(options.trace_uses_y2(1, false));
        let copy = replace_chart_with_options(xml, "3", &specs["3"], options).unwrap();
        assert_eq!(chart_options(&copy).unwrap()["3"], *options);
    }

    #[test]
    fn chart_imports_native_trace_options_without_losing_following_rows() {
        let fixtures = [
            (
                include_str!("../fixtures/mathcad15-charts-2d/13-trace-style.xmcd"),
                LegendPlacement::Below,
                ChartMarker::Cross,
                7,
            ),
            (
                include_str!("../fixtures/mathcad15-charts-2d/14-trace-width-legend.xmcd"),
                LegendPlacement::UpperRight,
                ChartMarker::Cross,
                15,
            ),
            (
                include_str!("../fixtures/mathcad15-charts-2d/15-trace-no-marker.xmcd"),
                LegendPlacement::UpperRight,
                ChartMarker::None,
                15,
            ),
        ];
        let baseline = include_str!("../fixtures/mathcad15-charts-2d/09-multi-x.xmcd");
        assert!(!chart_options(baseline).unwrap()["3"].show_legend);
        for (xml, placement, marker, size) in fixtures {
            let (specs, settings) = chart_models(xml).unwrap();
            let options = &settings["3"];
            assert!(options.show_legend);
            assert_eq!(options.appearance.legend_placement, placement);
            let [first, second, ..] = &options.appearance.traces;
            assert_eq!(first.line, ChartLine::Dashed);
            assert_eq!(first.color, Some([255, 0, 0]));
            assert_eq!(first.marker, marker);
            assert_eq!(first.marker_every, 13);
            assert_eq!(first.marker_size, size);
            assert_eq!(second.color, Some([0, 0, 255]));
            assert_eq!(second.line, ChartLine::Solid);
            assert!(second.secondary_y);
            let copy = replace_chart_with_options(xml, "3", &specs["3"], options).unwrap();
            assert_eq!(&chart_options(&copy).unwrap()["3"], options);
        }
    }

    #[test]
    fn chart_imports_native_mathcad_secondary_axis() {
        let fixtures = [
            (
                include_str!("../fixtures/mathcad15-charts-2d/00-primary.xmcd"),
                "x",
                "y",
                false,
                None,
                false,
            ),
            (
                include_str!("../fixtures/mathcad15-charts-2d/01-enabled.xmcd"),
                "x",
                "y",
                true,
                None,
                false,
            ),
            (
                include_str!("../fixtures/mathcad15-charts-2d/02-row.xmcd"),
                "x",
                "y; y",
                true,
                None,
                false,
            ),
            (
                include_str!("../fixtures/mathcad15-charts-2d/08-fixed-limit.xmcd"),
                "x",
                "y; y",
                true,
                Some(0.06),
                false,
            ),
            (
                include_str!("../fixtures/mathcad15-charts-2d/03-log-label.xmcd"),
                "x",
                "y; y",
                true,
                None,
                true,
            ),
            (
                include_str!("../fixtures/mathcad15-charts-2d/09-multi-x.xmcd"),
                "x; y",
                "y; y",
                true,
                Some(0.06),
                false,
            ),
            (
                include_str!("../fixtures/mathcad15-charts-2d/11-scaled-native.xmcd"),
                "x; y",
                "y; y",
                true,
                Some(0.06),
                false,
            ),
        ];
        for (xml, x, y, enabled, max, log) in fixtures {
            let specs = charts(xml).unwrap();
            let spec = specs.get("3").expect("expected chart in region 3");
            let expected = ChartSpec::Vectors {
                x: x.into(),
                y: y.into(),
            };
            assert_eq!(spec, &expected);
            let options = &chart_options(xml).unwrap()["3"];
            assert_eq!(options.y2_enabled, enabled);
            assert!(!options.trace_uses_y2(0, false));
            assert_eq!(options.trace_uses_y2(1, false), y.contains(';'));
            if enabled {
                let axis = options.secondary_axis(false).unwrap();
                assert_eq!(axis.max, max);
                assert_eq!(axis.logarithmic, log);
                assert_eq!(axis.label, if log { "A08-Y2-Control" } else { "" });
            }
        }

        let xml = include_str!("../fixtures/mathcad15-charts-2d/11-scaled-native.xmcd");
        let (specs, settings) = chart_models(xml).unwrap();
        let spec = &specs["3"];
        let options = &settings["3"];
        assert_eq!(options.appearance.traces[0].color, Some([255, 0, 0]));
        assert_eq!(options.appearance.traces[1].color, Some([0, 0, 255]));
        let mut sheet = crate::sheet::Sheet::import(xml).unwrap();
        sheet.full();
        let index = sheet
            .regions
            .iter()
            .position(|r| r.source_id == "3")
            .unwrap();
        let curves = sheet
            .chart_curves_with_options(index, spec, options)
            .unwrap();
        assert_eq!(curves[0].1.last(), Some(&Some([0.03, 0.005])));
        assert_eq!(curves[1].1.last(), Some(&Some([0.005, 0.005])));

        let mut override_options = options.clone();
        override_options.y2.as_mut().unwrap().max = Some(0.1);
        let edited = replace_chart_with_options(xml, "3", spec, &override_options).unwrap();
        let native_payload = |doc: &str| {
            let xml = document(doc).unwrap();
            let binary = xml
                .descendants()
                .find(|&n| named(n, WS, "binaryContent"))
                .unwrap();
            doc[binary.range()].to_owned()
        };
        assert_eq!(native_payload(&edited), native_payload(xml));
        assert_eq!(chart_options(&edited).unwrap()["3"], override_options);
    }

    #[test]
    fn secondary_axis_and_trace_role_roundtrip_in_chart_and_document_defaults() {
        let blank = include_str!("../examples/blank.xmcd");
        let spec = ChartSpec::Function {
            expression: "sin(x); cos(x)".into(),
            from: 0.,
            to: 5.,
        };
        let (legacy, id) = insert_region(blank, 12., 20., NewRegion::Chart(&spec)).unwrap();
        let original = chart_options(&legacy).unwrap().remove(&id).unwrap();
        assert!(!original.y2_enabled);
        assert!(original.y2.is_none());
        assert!(!original.trace_uses_y2(1, false));

        let mut options = original;
        options.y2_enabled = true;
        options.y2 = Some(SecondaryAxis {
            min: Some(100.),
            max: Some(10_000.),
            logarithmic: true,
            grid: true,
            grid_color: [12, 84, 176],
            show_markers: true,
            marker_values: [Some(200.), Some(1500.)],
            marker_expressions: Default::default(),
            marker_color: [174, 60, 5],
            numbers: false,
            divisions: 8,
            label: "Нагрузка & момент".into(),
        });
        options.appearance.traces[1].secondary_y = true;
        let edited = replace_chart_with_options(&legacy, &id, &spec, &options).unwrap();
        let edited = set_chart_defaults(&edited, &options).unwrap();
        let reopened = export_xml(&edited, true).unwrap();
        assert!(reopened.contains(" y2=\"true\""));
        assert!(reopened.contains(" grid-y2-color=\"0c54b0\""));
        let legacy_color = reopened.replace(" grid-y2-color=\"0c54b0\"", "");
        let malformed_color =
            reopened.replace("grid-y2-color=\"0c54b0\"", "grid-y2-color=\"wrong!\"");
        for xml in [legacy_color, malformed_color] {
            let actual = chart_options(&xml).unwrap();
            assert_eq!(
                actual[&id].y2.as_ref().unwrap().grid_color,
                SecondaryAxis::DEFAULT_GRID_COLOR,
            );
        }
        assert_eq!(chart_options(&reopened).unwrap()[&id], options);
        assert_eq!(chart_defaults(&reopened).unwrap(), Some(options.clone()));
        assert!(options.trace_uses_y2(1, false));
        assert!(!options.trace_uses_y2(0, false));
        assert!(!options.trace_uses_y2(1, true));

        options.y2_enabled = false;
        let disabled = replace_chart_with_options(&reopened, &id, &spec, &options).unwrap();
        let disabled = set_chart_defaults(&disabled, &options).unwrap();
        let disabled = export_xml(&disabled, true).unwrap();
        assert_eq!(disabled.matches(" y2=\"false\"").count(), 2);
        assert_eq!(chart_defaults(&disabled).unwrap(), Some(options.clone()));
        let disabled = &chart_options(&disabled).unwrap()[&id];
        assert_eq!(disabled, &options);
        assert!(disabled.y2.is_some());
        assert!(disabled.secondary_axis(false).is_none());
        assert!(!disabled.trace_uses_y2(1, false));
        let mut reenabled = disabled.clone();
        reenabled.y2_enabled = true;
        assert_eq!(reenabled.secondary_axis(false), options.y2.as_ref());
        assert!(reenabled.trace_uses_y2(1, false));
    }

    #[test]
    fn mapped_axes_bounds_use_valid_samples_from_their_own_series() {
        let mut options = ChartOptions {
            y2_enabled: true,
            y2: Some(SecondaryAxis {
                logarithmic: true,
                max: Some(0.01),
                ..Default::default()
            }),
            ..Default::default()
        };
        options.appearance.traces[1].secondary_y = true;
        let primary = [Some([1., 2.]), Some([3., 4.])];
        let invalid_y2 = [Some([100., -5.])];
        let valid_y2 = [Some([4., 0.0001]), Some([5., 0.001])];
        let curves = |secondary: &[Option<[f64; 2]>]| {
            options
                .mapped_bounds([(0, primary.as_slice()), (1, secondary)], false)
                .unwrap()
        };
        assert_eq!(curves(&invalid_y2), [[0.9, 3.1], [1.9, 4.1], [-3., -2.]]);
        assert_eq!(curves(&valid_y2), [[0.8, 5.2], [1.9, 4.1], [-4.05, -2.]]);
        assert_eq!(
            options
                .mapped_bounds([(1, valid_y2.as_slice())], false)
                .unwrap()[1],
            [0., 1.]
        );
    }

    #[test]
    fn matrix_formula_writes_native_order_and_roundtrips_through_the_editor() {
        let blank = include_str!("../examples/blank.xmcd");
        let (xml, _) = insert_region(
            blank,
            12.,
            20.,
            NewRegion::Formula("A := [1, 2, 3; 4, 5, 6]"),
        )
        .unwrap();
        let doc = document(&xml).unwrap();
        let matrix = doc
            .descendants()
            .find(|&node| named(node, ML, "matrix"))
            .unwrap();
        let cells: Vec<_> = elements(matrix).map(|n| n.text().unwrap()).collect();
        assert_eq!(cells, ["1", "4", "2", "5", "3", "6"]);
        assert!(xml.contains(COLUMN_MAJOR_MATRIX));
        let formula = FormulaSource::from_statement(matrix.parent().unwrap(), false).unwrap();
        assert_eq!(formula.source.as_deref(), Some("A := [1, 2, 3; 4, 5, 6]"));
        let mut sheet = crate::sheet::Sheet::import(&xml).unwrap();
        sheet.full();
        assert_eq!(sheet.display(0).unwrap(), "2×3 [1, 2, 3; 4, 5, 6]");
    }

    #[test]
    fn matrix_clipboard_preserves_layout_between_legacy_and_native_documents() {
        let blank = include_str!("../examples/blank.xmcd");
        let source = blank.replace(
            "<regions/>",
            r#"<regions><region region-id="1" left="12" top="20"><math><ml:eval><ml:apply><ml:id>cfft</ml:id><ml:matrix rows="2" cols="3"><ml:real>1</ml:real><ml:real>2</ml:real><ml:real>3</ml:real><ml:real>4</ml:real><ml:real>5</ml:real><ml:real>6</ml:real></ml:matrix></ml:apply></ml:eval></math></region></regions>"#,
        );
        assert_ne!(source, blank);
        let native = blank.replace("List-rs", "Mathcad Professional 14.1");
        let copied = copy_regions(&source, &["1".into()]).unwrap();
        let (destination, _) = paste_regions(&native, &copied, 24., 48.).unwrap();
        assert!(destination.contains(COLUMN_MAJOR_MATRIX));
        let mut original = crate::sheet::Sheet::import(&source).unwrap();
        original.full();
        let mut pasted = crate::sheet::Sheet::import(&destination).unwrap();
        pasted.full();
        let value = original.export_csv(0, ';', Some(15)).unwrap();
        assert_eq!(value, pasted.export_csv(0, ';', Some(15)).unwrap());
        let copied_again = copy_regions(&destination, &["1".into()]).unwrap();
        let (destination, _) = paste_regions(blank, &copied_again, 36., 36.).unwrap();
        let mut pasted_again = crate::sheet::Sheet::import(&destination).unwrap();
        pasted_again.full();
        assert_eq!(value, pasted_again.export_csv(0, ';', Some(15)).unwrap());
    }

    #[test]
    fn general_axis_format_uses_the_configured_cutoff_and_precision() {
        let mut appearance = ChartAppearance {
            digits: 2,
            trailing_zeros: true,
            exponential_threshold: Some(3),
            ..ChartAppearance::default()
        };
        assert_eq!(appearance.tick(999.), "999.00");
        assert_eq!(appearance.tick(1000.), "1.00e3");
        assert_eq!(appearance.tick(-1000.), "-1.00e3");
        assert_eq!(appearance.tick(0.), "0.00");
        assert_eq!(appearance.tick(0.000125), "1.25e-4");
        assert_eq!(appearance.tick(-0.0001), "-1.00e-4");
        appearance.trailing_zeros = false;
        assert_eq!(appearance.tick(1000.), "1e3");
        appearance.digits = 4;
        assert_eq!(appearance.tick(0.001), "0.001");
        appearance.exponential_threshold = Some(0);
        assert_eq!(appearance.tick(1.), "1e0");
        assert_eq!(appearance.tick(0.5), "0.5");
        assert_eq!(appearance.tick(0.), "0");
    }

    #[test]
    fn axis_cutoff_preserves_legacy_output_and_other_formats() {
        let legacy = ChartAppearance {
            digits: 2,
            trailing_zeros: true,
            ..ChartAppearance::default()
        };
        assert_eq!(legacy.tick(1000.), "1000.00");
        assert_eq!(legacy.tick(10_000.), "1.0e4");
        assert_eq!(legacy.tick(-10_000.), "-1.0e4");
        assert_eq!(legacy.tick(0.000126), "1.3e-4");
        for format in [
            AxisNumber::Decimal,
            AxisNumber::Scientific,
            AxisNumber::Engineering,
            AxisNumber::Fraction,
        ] {
            let appearance = ChartAppearance {
                number: format,
                ..legacy.clone()
            };
            let configured = ChartAppearance {
                exponential_threshold: Some(0),
                ..appearance.clone()
            };
            for value in [-10_000., 0., 0.000125, 2.5] {
                assert_eq!(configured.tick(value), appearance.tick(value));
            }
        }
    }

    #[test]
    fn axis_cutoff_roundtrips_in_chart_and_worksheet_defaults() {
        let blank = include_str!("../examples/blank.xmcd");
        let spec = ChartSpec::Function {
            expression: "sin(x)".into(),
            from: 0.,
            to: 5.,
        };
        let (xml, id) = insert_region(blank, 12., 20., NewRegion::Chart(&spec)).unwrap();
        assert_eq!(
            chart_options(&xml).unwrap()[&id]
                .appearance
                .exponential_threshold,
            None
        );
        assert!(!xml.contains("axis-exponential-threshold"));

        let mut options = ChartOptions::default();
        options.appearance.exponential_threshold = Some(0);
        let xml = replace_chart_with_options(&xml, &id, &spec, &options).unwrap();
        let mut defaults = options.clone();
        defaults.appearance.exponential_threshold = Some(12);
        let xml = set_chart_defaults(&xml, &defaults).unwrap();
        let xml = export_xml(&xml, true).unwrap();
        assert_eq!(chart_options(&xml).unwrap()[&id], options);
        assert_eq!(chart_defaults(&xml).unwrap(), Some(defaults));

        let malformed = xml.replace(
            r#"axis-exponential-threshold="0""#,
            r#"axis-exponential-threshold="wrong""#,
        );
        assert_eq!(
            chart_options(&malformed).unwrap()[&id]
                .appearance
                .exponential_threshold,
            None
        );
        let out_of_range = xml.replace(
            r#"axis-exponential-threshold="12""#,
            r#"axis-exponential-threshold="99""#,
        );
        assert_eq!(
            chart_defaults(&out_of_range)
                .unwrap()
                .unwrap()
                .appearance
                .exponential_threshold,
            Some(ChartAppearance::MAX_EXPONENTIAL_THRESHOLD)
        );
    }

    #[test]
    fn chart_marker_settings_roundtrip_in_chart_and_worksheet_defaults() {
        let blank = include_str!("../examples/blank.xmcd");
        let spec = ChartSpec::Function {
            expression: "sin(x); cos(x)".into(),
            from: 0.,
            to: 5.,
        };
        let (xml, id) = insert_region(blank, 12., 20., NewRegion::Chart(&spec)).unwrap();
        let mut options = ChartOptions::default();
        assert_eq!(chart_options(&xml).unwrap()[&id], options);
        assert!(!xml.contains("trace-0-marker"));
        options.appearance.traces[0].marker = ChartMarker::Diamond;
        options.appearance.traces[0].marker_size = 12;
        options.appearance.traces[0].marker_every = 250;
        options.appearance.traces[1].marker = ChartMarker::None;
        let xml = replace_chart_with_options(&xml, &id, &spec, &options).unwrap();
        let xml = set_chart_defaults(&xml, &options).unwrap();
        let xml = export_xml(&xml, true).unwrap();
        assert_eq!(chart_options(&xml).unwrap()[&id], options);
        assert_eq!(chart_defaults(&xml).unwrap().as_ref(), Some(&options));

        let malformed = xml
            .replace(r#"trace-0-marker="diamond""#, r#"trace-0-marker="other""#)
            .replace(
                r#"trace-0-marker-size="12""#,
                r#"trace-0-marker-size="100""#,
            )
            .replace(
                r#"trace-0-marker-every="250""#,
                r#"trace-0-marker-every="never""#,
            );
        let options = chart_defaults(&malformed).unwrap().unwrap();
        let style = &options.appearance.traces[0];
        assert_eq!(style.marker, ChartMarker::Auto);
        assert_eq!(style.marker_size, 16);
        assert_eq!(style.marker_every, 0);
        assert_eq!(style.marker_shape(false), None);
        assert_eq!(style.marker_shape(true), Some(ChartMarker::Circle));
    }

    #[test]
    fn writes_a_copy_once_and_refuses_to_replace_it() {
        let path =
            std::env::temp_dir().join(format!("list-rs-copy-test-{}.xmcd", std::process::id()));
        write_copy(&path, "<first/>").unwrap();
        let second = write_copy(&path, "<second/>");
        let actual = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        assert!(second.is_err());
        assert_eq!(actual, "<first/>");
    }

    #[test]
    fn edited_export_invalidates_math_caches_and_keeps_plot_data() {
        let old = format!(
            r#"<?xml version="1.0" encoding="UTF-16"?>
            <?validation-md5-digest 1234?>
            <worksheet xmlns="{WS}" xmlns:ml="{ML}"><regions>
                <region><math><ml:eval><ml:real>1</ml:real><ml:result><ml:real>1</ml:real></ml:result></ml:eval></math><rendering item-idref="2"/></region>
                <region><plot item-idref="5"/><rendering item-idref="6"/></region>
            </regions><binaryContent>DATA</binaryContent></worksheet>"#
        );
        let new = export_xml(&old, true).unwrap();
        assert!(new.starts_with(r#"<?xml version="1.0" encoding="UTF-8"?>"#));
        assert!(!new.contains("validation-md5"));
        assert!(!new.contains("ml:result"));
        assert!(!new.contains("item-idref=\"2\""));
        assert!(new.contains("item-idref=\"6\""));
        assert!(new.contains("<binaryContent>DATA</binaryContent>"));
        Document::parse(&new).unwrap();
    }

    #[test]
    fn move_copy_paste_and_delete_regions_preserve_other_coordinates() {
        let blank = include_str!("../examples/blank.xmcd");
        let (xml, id_a) = insert_region(blank, 12., 20., NewRegion::Formula("a := 2")).unwrap();
        let (xml, id_b) =
            insert_region(&xml, 12., 80., NewRegion::Formula("b := a + 5 =")).unwrap();
        let (xml, id_c) = insert_region(&xml, 200., 50., NewRegion::Text("Заметка")).unwrap();

        // Move definition `a` below `b`
        let moved = move_regions(&xml, &[(id_a.clone(), 12., 140.)]).unwrap();
        let doc = document(&moved).unwrap();
        let regions: Vec<_> = elements(
            elements(doc.root_element())
                .find(|&n| named(n, WS, "regions"))
                .unwrap(),
        )
        .collect();
        let by_id = |id: &str| {
            regions
                .iter()
                .find(|n| n.attribute("region-id") == Some(id))
                .copied()
                .unwrap()
        };
        assert_eq!(by_id(&id_a).attribute("top"), Some("140"));
        assert_eq!(by_id(&id_a).attribute("align-y"), Some("150"));
        assert_eq!(by_id(&id_b).attribute("top"), Some("80"));
        assert_eq!(by_id(&id_c).attribute("left"), Some("200"));
        assert_eq!(by_id(&id_c).attribute("top"), Some("50"));

        // Copy and paste `a` and `c`
        let copied = copy_regions(&xml, &[id_a.clone(), id_c.clone()]).unwrap();
        assert_eq!(copied.len(), 2);
        let (pasted, new_ids) = paste_regions(&xml, &copied, 30., 200.).unwrap();
        assert_eq!(new_ids.len(), 2);

        // Delete pasted regions
        let cleaned = delete_regions(&pasted, &new_ids).unwrap();
        let cleaned_doc = document(&cleaned).unwrap();
        let remaining = elements(
            elements(cleaned_doc.root_element())
                .find(|&n| named(n, WS, "regions"))
                .unwrap(),
        )
        .count();
        assert_eq!(remaining, 3);
    }

    #[test]
    fn chart_imports_native_mathcad_xy_plots_from_binary_content() {
        let xml = include_str!("../fixtures/Complex_numbers_variant_24_calculations.xmcd");
        let parsed = charts(xml).unwrap();
        assert_eq!(parsed.len(), 3);
        match parsed.get("119").unwrap() {
            ChartSpec::Vectors { x, y } => {
                assert_eq!(x, "Xp");
                assert_eq!(y, "Yp");
            }
            _ => panic!("expected vectors chart"),
        }
        match parsed.get("142").unwrap() {
            ChartSpec::Vectors { x, y } => {
                assert_eq!(x, "Xc; Xa");
                assert_eq!(y, "Yc; Ya");
            }
            _ => panic!("expected multi-trace vectors chart"),
        }
        match parsed.get("153").unwrap() {
            ChartSpec::Vectors { x, y } => {
                assert_eq!(x, "Xr");
                assert_eq!(y, "Yr");
            }
            _ => panic!("expected vectors chart"),
        }
    }

    #[test]
    fn sets_and_clears_display_unit_and_sheet_precision() {
        let blank = include_str!("../examples/blank.xmcd");
        let (xml, _) =
            insert_region(blank, 12., 20., NewRegion::Formula("p := 1 * MPa =")).unwrap();
        let xml = set_display_unit(&xml, "1", Some("kPa")).unwrap();
        let xml = set_sheet_precision(&xml, Some(4)).unwrap();
        assert_eq!(read_sheet_precision(&xml).unwrap(), Some(4));

        let mut sheet = crate::sheet::Sheet::import(&xml).unwrap();
        sheet.full();
        assert_eq!(
            sheet.display_with_precision(0, Some(4)).unwrap(),
            "1000 kPa"
        );

        let cleared = set_display_unit(&xml, "1", None).unwrap();
        let cleared = set_sheet_precision(&cleared, None).unwrap();
        assert_eq!(read_sheet_precision(&cleared).unwrap(), None);
        let mut sheet2 = crate::sheet::Sheet::import(&cleared).unwrap();
        sheet2.full();
        assert_eq!(sheet2.display_unit_label(0), None);
    }

    #[test]
    fn whole_region_format_rejects_text_with_inline_markup() {
        let (xml, id) = insert_region(
            crate::BLANK,
            18.,
            24.,
            NewRegion::StyledText("Исходный текст", TextStyle::Normal),
        )
        .unwrap();
        let xml = xml.replace("Исходный текст", "<b>Исходный</b> текст");
        let format = TextFormat {
            size: 20,
            ..TextFormat::for_heading(0)
        };
        assert!(format_text_region(&xml, &id, format).is_err());
    }

    #[test]
    fn updates_native_region_attributes_and_preserves_the_existing_note_namespace() {
        use crate::presentation::RegionProperties;

        let (xml, id) = insert_region(crate::BLANK, 12., 25., NewRegion::Text("Данные")).unwrap();
        let xml = xml.replacen(
            &format!(r#"region-id="{id}""#),
            &format!(
                r#"region-id="{id}" tag='До' background-color='#abc' show-border='1' xmlns:other="{LIST_NS}" other:region-note='до' custom='сохранить'"#
            ),
            1,
        );
        let get_properties = |xml: &str| {
            let doc = document(xml).unwrap();
            let region = doc
                .descendants()
                .find(|node| node.attribute("region-id") == Some(id.as_str()))
                .unwrap();
            RegionProperties::read(region)
        };
        let before = get_properties(&xml);
        assert_eq!(before.background, Some([0xaa, 0xbb, 0xcc]));
        assert!(before.border);
        assert_eq!(set_region_properties(&xml, &id, &before).unwrap(), xml);
        let after = RegionProperties {
            tag: "L' & R".into(),
            note: "первый\nвторой".into(),
            ..before
        };
        let updated = set_region_properties(&xml, &id, &after).unwrap();
        assert_eq!(get_properties(&updated), after);
        assert!(updated.contains("other:region-note='первый&#10;второй'"));
        assert!(updated.contains("custom='сохранить'"));
        assert!(updated.contains("background-color='#abc' show-border='1'"));
    }

    #[test]
    fn edits_styled_text_page_breaks_and_page_settings() {
        let blank = include_str!("../examples/blank.xmcd");
        let (xml, id_txt) = insert_region(
            blank,
            12.,
            20.,
            NewRegion::StyledText("Заголовок расчёта", TextStyle::Heading1),
        )
        .unwrap();
        let (xml, _) = insert_region(&xml, 12., 400., NewRegion::PageBreak).unwrap();
        let xml =
            replace_text_region(&xml, &id_txt, "Раздел 1\nОписание", TextStyle::Heading2).unwrap();
        let settings = PageSettings {
            header: "Инженерный отчёт".into(),
            footer: "Проект Лист".into(),
            show_page_numbers: true,
            page_height: 780.0,
            ..PageSettings::default()
        };
        let xml = set_page_settings(&xml, &settings).unwrap();
        assert_eq!(read_page_settings(&xml).unwrap(), settings);
        let sheet = crate::sheet::Sheet::import(&xml).unwrap();
        assert_eq!(sheet.regions[0].visual.heading, 2);
        assert_eq!(sheet.regions[0].text.as_deref(), Some("Раздел 1\nОписание"));
        assert_eq!(sheet.regions[1].text.as_deref(), Some("Разрыв страницы"));
    }

    #[test]
    fn stores_and_reads_3d_surface_and_contour_specs() {
        let blank = include_str!("../examples/blank.xmcd");
        let mut spec = Plot3dSpec::default_surface();
        spec.yaw_deg = 52.0;
        spec.pitch_deg = 24.0;
        let (xml, id) = insert_region(blank, 12., 20., NewRegion::Plot3d(&spec)).unwrap();
        let parsed = plots3d(&xml).unwrap();
        assert_eq!(parsed.get(&id), Some(&spec));
        let updated = Plot3dSpec {
            mode: Plot3dMode::Contour,
            yaw_deg: 75.0,
            ..spec
        };
        let xml2 = replace_plot3d(&xml, &id, &updated).unwrap();
        assert_eq!(plots3d(&xml2).unwrap().get(&id), Some(&updated));
    }

    #[test]
    fn locked_area_password_survives_copy_and_requires_the_correct_secret() {
        let source = include_str!("../fixtures/editor-region-geometry.xmcd");
        let password = "Строка & знак 42 ";
        let options = AreaLockOptions {
            collapse: false,
            allow_toggle: true,
        };
        let locked = set_area_lock_with_password(source, "1", Some(options), password).unwrap();
        let another = set_area_lock_with_password(source, "1", Some(options), password).unwrap();
        assert_ne!(locked, another);
        assert!(!locked.contains("Строка"));
        assert!(areas(&locked).unwrap()[0].requires_password());
        assert!(set_area_lock(&locked, "1", None).is_err());
        assert!(set_area_lock_with_password(&locked, "1", None, password.trim()).is_err());
        let clipboard = encode_area_clipboard(&locked, "1").unwrap();
        let (pasted, id) = paste_area_clipboard(crate::BLANK, &clipboard, 25., 100.).unwrap();
        assert!(areas(&pasted).unwrap()[0].requires_password());
        assert!(toggle_area(&pasted, &id).is_ok());
        assert!(set_area_locked(&pasted, &id, false).is_err());
        let unlocked = set_area_lock_with_password(&pasted, &id, None, password).unwrap();
        assert!(!areas(&unlocked).unwrap()[0].requires_password());
        let relocked = set_area_locked(&unlocked, &id, true).unwrap();
        assert!(set_area_locked(&relocked, &id, false).is_ok());
        let damaged = locked.replace(AREA_PASSWORD_PREFIX, "future:");
        assert!(set_area_lock_with_password(&damaged, "1", None, password).is_err());
    }

    #[test]
    fn locked_area_can_toggle_without_allowing_edits_when_enabled() {
        let source = include_str!("../fixtures/editor-region-geometry.xmcd");
        let locked = source.replace(
            "collapsed=\"true\"",
            "collapsed=\"true\" locked=\"true\" allow-toggle=\"true\"",
        );
        let expanded = toggle_area(&locked, "1").unwrap();
        assert!(areas(&expanded).unwrap()[0].locked);
        assert!(!areas(&expanded).unwrap()[0].collapsed);
        assert!(resize_region(&expanded, "5", 200., 60.).is_err());
        assert!(areas(&toggle_area(&expanded, "1").unwrap()).unwrap()[0].collapsed);

        let initial = toggle_area(source, "1").unwrap();
        let options = AreaLockOptions {
            collapse: true,
            allow_toggle: true,
        };
        let xml = set_area_lock(&initial, "1", Some(options)).unwrap();
        let copied = encode_area_clipboard(&xml, "1").unwrap();
        let (pasted, id) = paste_area_clipboard(crate::BLANK, &copied, 42., 100.).unwrap();
        let area = areas(&pasted).unwrap().remove(0);
        assert!(area.locked && area.collapsed && area.can_toggle());
        let unlocked = set_area_lock(&pasted, &id, None).unwrap();
        assert!(!areas(&unlocked).unwrap()[0].locked);
        let relocked = set_area_locked(&unlocked, &id, true).unwrap();
        assert!(toggle_area(&relocked, &id).is_err());
    }

    #[test]
    fn locked_area_rejects_sheet_edits_to_its_content_and_bounds() {
        let source = include_str!("../fixtures/editor-region-geometry.xmcd");
        let locked = source.replace("collapsed=\"true\"", "collapsed=\"true\" locked=\"true\"");
        assert!(insert_region(&locked, 50., 440., NewRegion::Text("Новая заметка")).is_err());
        assert!(resize_region(&locked, "5", 200., 60.).is_err());
        assert!(move_regions(&locked, &[("5".into(), 50., 250.)]).is_err());
        assert!(move_regions(&locked, &[("1".into(), 50., 430.)]).is_err());
        assert!(delete_regions(&locked, &["5".into()]).is_err());
        assert!(cut_area(&locked, "1").is_err());
        assert!(delete_area(&locked, "1").is_err());
        assert!(toggle_area(&locked, "1").is_err());
        assert!(update_area(&locked, "1", "Новое имя", 380., 500.).is_err());
        assert!(shift_sheet_rows(&locked, 390., 20., true).is_err());
        assert!(insert_region(&locked, 50., 600., NewRegion::Text("За областью")).is_ok());
        let payload = encode_area_clipboard(&locked, "1").unwrap();
        let (pasted, _) = paste_area_clipboard(crate::BLANK, &payload, 42., 100.).unwrap();
        assert!(areas(&pasted).unwrap()[0].locked);
        assert!(delete_regions(&pasted, &["1".into()]).is_err());
        let open = set_area_locked(&pasted, "1", false).unwrap();
        assert!(delete_regions(&open, &["1".into()]).is_ok());
    }

    #[test]
    fn area_display_survives_clipboard_toggling_and_geometry_updates() {
        let source = include_str!("../fixtures/editor-region-geometry.xmcd");
        assert_eq!(areas(source).unwrap()[0].display, AreaDisplay::default());
        let display = AreaDisplay {
            show_icon: false,
            show_title: false,
            ..AreaDisplay::default()
        };
        let changed = set_area_display(source, "1", display).unwrap();
        assert_eq!(set_area_display(&changed, "1", display).unwrap(), changed);
        assert!(set_area_display(&changed, "999", display).is_err());
        let changed = update_area(&changed, "1", "Проверка", 380., 500.).unwrap();
        let changed = toggle_area(&changed, "1").unwrap();
        let payload = encode_area_clipboard(&changed, "1").unwrap();
        let (pasted, _) = paste_area_clipboard(crate::BLANK, &payload, 42., 100.).unwrap();
        let pasted = areas(&pasted).unwrap().remove(0);
        assert_eq!(pasted.display, display);
        assert_eq!(pasted.title, "Проверка");
        assert_eq!(
            (pasted.top, pasted.bottom, pasted.collapsed),
            (100., 220., false)
        );
    }

    #[test]
    fn area_clipboard_supports_empty_areas_and_rejects_occupied_or_protected_edits() {
        let source = include_str!("../fixtures/editor-region-geometry.xmcd");
        let payload = encode_area_clipboard(source, "1").unwrap();
        assert!(paste_area_clipboard(source, &payload, 20., 280.)
            .unwrap_err()
            .contains("свободную полосу"));
        assert!(paste_area_clipboard(source, &payload, 20., 390.).is_err());
        assert!(paste_area_clipboard(source, &payload, 20., MAX_REGION_COORDINATE).is_err());
        let taller = resize_region(source, "5", 155., 110.).unwrap();
        let taller = encode_area_clipboard(&taller, "1").unwrap();
        let (occupied, _) =
            insert_region(source, 20., 700., NewRegion::Text("Ниже границы области")).unwrap();
        assert!(paste_area_clipboard(&occupied, &taller, 20., 560.).is_err());
        let (pasted, id) = paste_area_clipboard(source, &payload, 20., 560.).unwrap();
        assert_eq!(id, "2");
        assert!(areas(&pasted).unwrap()[1].collapsed);
        assert!(pasted.contains(r#"top="600""#));

        let protected = set_region_properties(
            source,
            "5",
            &crate::sheet::RegionProperties {
                protected: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(cut_area(&protected, "1").is_err());
        assert!(encode_area_clipboard(&protected, "1").is_ok());
        let (removed, ids) = cut_area(source, "1").unwrap();
        assert_eq!(ids, ["5"]);
        assert!(areas(&removed).unwrap().is_empty());
        assert!(removed.contains(r#"region-id="4""#));

        let (empty, id) = insert_area(crate::BLANK, "Пустая область", 40., 140.).unwrap();
        let payload = encode_area_clipboard(&empty, &id).unwrap();
        let (pasted, _) = paste_area_clipboard(crate::BLANK, &payload, 20., 700.).unwrap();
        assert_eq!(areas(&pasted).unwrap()[0].bottom, 800.);
        assert!(clipboard_region_ids(&pasted).unwrap().is_empty());

        let (overlapped, _) = insert_area(source, "Пересечение", 405., 480.).unwrap();
        assert!(encode_area_clipboard(&overlapped, "1").is_err());
        assert!(cut_area(&overlapped, "1").is_err());
    }

    #[test]
    fn stores_collapsible_areas_and_embedded_images_in_xmcd() {
        let blank = include_str!("../examples/blank.xmcd");
        let (xml, area_id) = insert_area(blank, "Расчёт балки", 10., 220.).unwrap();
        let list = areas(&xml).unwrap();
        assert_eq!(list.len(), 1);
        assert!(!list[0].collapsed);
        let xml = toggle_area(&xml, &area_id).unwrap();
        assert!(areas(&xml).unwrap()[0].collapsed);

        let raw = vec![137u8, 80, 78, 71, 13, 10, 26, 10];
        let b64 = encode_base64(&raw);
        assert_eq!(decode_base64(&b64).unwrap(), raw);
        let img = ImageSpec {
            name: "scheme.png".into(),
            mime: "image/png".into(),
            width: 320,
            height: 200,
            data_base64: b64,
        };
        let (xml, img_id) = insert_region(&xml, 12., 260., NewRegion::Image(&img)).unwrap();
        assert_eq!(images(&xml).unwrap().get(&img_id), Some(&img));
    }

    #[test]
    fn tokenizes_degree_celsius_and_fahrenheit_units() {
        let blank = include_str!("../examples/blank.xmcd");
        let (xml, id) =
            insert_region(blank, 12., 20., NewRegion::Formula("T := C(100) =")).unwrap();
        let xml_c = set_display_unit(&xml, &id, Some("°C")).unwrap();
        let mut s_c = crate::sheet::Sheet::import(&xml_c).unwrap();
        s_c.full();
        assert_eq!(s_c.display(0).unwrap(), "100 °C");

        let xml_f = set_display_unit(&xml_c, &id, Some("°F")).unwrap();
        let mut s_f = crate::sheet::Sheet::import(&xml_f).unwrap();
        s_f.full();
        assert_eq!(s_f.display(0).unwrap(), "212 °F");
    }
}
