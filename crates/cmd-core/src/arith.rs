//! `SET /A`: 32-bit signed integer expressions with C-like operators, variables by bare name and
//! compound assignment.
//!
//! Precedence, lowest first: `,` · assignment (`= *= /= %= += -= &= ^= |= <<= >>=`) · `|` · `^` ·
//! `&` · `<< >>` · `+ -` · `* / %` · unary `! ~ - +` · parentheses.

use std::fmt;

/// What an expression reads and writes.
pub trait ArithVars {
    fn get(&self, name: &str) -> Option<String>;
    fn set(&mut self, name: &str, value: i32);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ArithError {
    MissingOperand,
    MissingOperator,
    Unbalanced,
    DivideByZero,
    InvalidNumber,
    TooLarge,
}

impl fmt::Display for ArithError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ArithError::MissingOperand => "Missing operand.",
            ArithError::MissingOperator => "Missing operator.",
            ArithError::Unbalanced => "Unbalanced parentheses.",
            ArithError::DivideByZero => "Divide by zero error.",
            ArithError::InvalidNumber => {
                "Invalid number.  Numeric constants are either decimal (17),\nhexadecimal (0x11), or octal (021)."
            }
            ArithError::TooLarge => "Invalid number.  Numbers are limited to 32-bits of precision.",
        })
    }
}

impl ArithError {
    /// The ERRORLEVEL cmd.exe leaves after the error: the message's resource id (recorded from
    /// cmd.exe, spec §6 `SET`).
    pub fn code(&self) -> i32 {
        match self {
            ArithError::Unbalanced => 1073750988,
            ArithError::MissingOperand => 1073750989,
            ArithError::MissingOperator => 1073750990,
            ArithError::InvalidNumber => 1073750991,
            ArithError::TooLarge => 1073750992,
            ArithError::DivideByZero => 1073750993,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(i64),
    Ident(String),
    Op(&'static str),
}

const OPS: [&str; 26] = [
    "<<=", ">>=", "<<", ">>", "*=", "/=", "%=", "+=", "-=", "&=", "^=", "|=", "(", ")", "!", "~", "-", "+", "*", "/",
    "%", "&", "^", "|", "=", ",",
];

fn tokenize(expr: &str) -> Result<Vec<Tok>, ArithError> {
    let mut toks = Vec::new();
    let s: Vec<char> = expr.chars().filter(|&c| c != '"').collect();
    let mut i = 0;
    'outer: while i < s.len() {
        let ch = s[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        for op in OPS {
            if s[i..].iter().take(op.len()).copied().eq(op.chars()) {
                toks.push(Tok::Op(op));
                i += op.len();
                continue 'outer;
            }
        }
        let start = i;
        while i < s.len() && !s[i].is_whitespace() && !"()!~-+*/%&^|=,<>".contains(s[i]) {
            i += 1;
        }
        if i == start {
            // A lone `<` or `>` is no operator (`3>2` is "Missing operator.", recorded from cmd.exe).
            return Err(ArithError::MissingOperator);
        }
        let word: String = s[start..i].iter().collect();
        if ch.is_ascii_digit() {
            toks.push(Tok::Num(parse_number(&word)?));
        } else {
            toks.push(Tok::Ident(word));
        }
    }
    Ok(toks)
}

/// Parses a numeric constant: decimal, `0x` hexadecimal or leading-zero octal.
pub fn parse_number(word: &str) -> Result<i64, ArithError> {
    let lower = word.to_ascii_lowercase();
    let (digits, radix) = if let Some(hex) = lower.strip_prefix("0x") {
        (hex.to_string(), 16)
    } else if lower.len() > 1 && lower.starts_with('0') {
        (lower[1..].to_string(), 8)
    } else {
        (lower.clone(), 10)
    };
    let value = i64::from_str_radix(&digits, radix).map_err(|_| ArithError::InvalidNumber)?;
    if value > u32::MAX as i64 || (radix == 10 && value > i32::MAX as i64 + 1) {
        return Err(ArithError::TooLarge);
    }
    Ok(value)
}

/// The numeric value of a variable's text: leading whitespace and sign allowed, anything
/// unparsable is 0, as cmd reads it.
fn value_of(text: &str) -> i32 {
    let t = text.trim();
    let (neg, digits) = match t.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, t.strip_prefix('+').unwrap_or(t)),
    };
    let end = digits.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(digits.len());
    let v = parse_number(&digits[..end]).unwrap_or(0) as i32;
    if neg { v.wrapping_neg() } else { v }
}

struct Eval<'a> {
    toks: Vec<Tok>,
    i: usize,
    vars: &'a mut dyn ArithVars,
}

impl Eval<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.i)
    }

    fn peek_op(&self) -> Option<&'static str> {
        match self.peek() {
            Some(Tok::Op(o)) => Some(o),
            _ => None,
        }
    }

    fn list(&mut self) -> Result<i32, ArithError> {
        let mut v = self.assign()?;
        while self.peek_op() == Some(",") {
            self.i += 1;
            v = self.assign()?;
        }
        Ok(v)
    }

    fn assign(&mut self) -> Result<i32, ArithError> {
        if let (Some(Tok::Ident(name)), Some(Tok::Op(op))) = (self.toks.get(self.i), self.toks.get(self.i + 1)) {
            if op.ends_with('=') {
                let (name, op) = (name.clone(), *op);
                self.i += 2;
                let rhs = self.assign()?;
                let cur = self.var(&name);
                let v = match op {
                    "=" => rhs,
                    _ => apply(&op[..op.len() - 1], cur, rhs)?,
                };
                self.vars.set(&name, v);
                return Ok(v);
            }
        }
        self.binary(0)
    }

    fn binary(&mut self, level: usize) -> Result<i32, ArithError> {
        const LEVELS: [&[&str]; 6] = [&["|"], &["^"], &["&"], &["<<", ">>"], &["+", "-"], &["*", "/", "%"]];
        if level == LEVELS.len() {
            return self.unary();
        }
        let mut v = self.binary(level + 1)?;
        while let Some(op) = self.peek_op().filter(|o| LEVELS[level].contains(o)) {
            self.i += 1;
            let rhs = self.binary(level + 1)?;
            v = apply(op, v, rhs)?;
        }
        Ok(v)
    }

    fn unary(&mut self) -> Result<i32, ArithError> {
        match self.peek_op() {
            Some("!") => {
                self.i += 1;
                Ok((self.unary()? == 0) as i32)
            }
            Some("~") => {
                self.i += 1;
                Ok(!self.unary()?)
            }
            Some("-") => {
                self.i += 1;
                Ok(self.unary()?.wrapping_neg())
            }
            Some("+") => {
                self.i += 1;
                self.unary()
            }
            _ => self.primary(),
        }
    }

    fn primary(&mut self) -> Result<i32, ArithError> {
        match self.peek().cloned() {
            Some(Tok::Num(n)) => {
                self.i += 1;
                Ok(n as u32 as i32)
            }
            Some(Tok::Ident(name)) => {
                self.i += 1;
                Ok(self.var(&name))
            }
            Some(Tok::Op("(")) => {
                self.i += 1;
                let v = self.list()?;
                if self.peek_op() != Some(")") {
                    return Err(ArithError::Unbalanced);
                }
                self.i += 1;
                Ok(v)
            }
            Some(Tok::Op(")")) => Err(ArithError::Unbalanced),
            _ => Err(ArithError::MissingOperand),
        }
    }

    fn var(&self, name: &str) -> i32 {
        self.vars.get(name).map(|t| value_of(&t)).unwrap_or(0)
    }
}

fn apply(op: &str, a: i32, b: i32) -> Result<i32, ArithError> {
    Ok(match op {
        "|" => a | b,
        "^" => a ^ b,
        "&" => a & b,
        // A count outside 0..32 shifts everything out (recorded from cmd.exe: 1<<32 is 0).
        "<<" if !(0..32).contains(&b) => 0,
        ">>" if !(0..32).contains(&b) => a >> 31,
        "<<" => a.wrapping_shl(b as u32),
        ">>" => a.wrapping_shr(b as u32),
        "+" => a.wrapping_add(b),
        "-" => a.wrapping_sub(b),
        "*" => a.wrapping_mul(b),
        "/" if b == 0 => return Err(ArithError::DivideByZero),
        "/" => a.wrapping_div(b),
        "%" if b == 0 => return Err(ArithError::DivideByZero),
        "%" => a.wrapping_rem(b),
        _ => return Err(ArithError::MissingOperator),
    })
}

/// Evaluates an expression and returns the value of its last term.
pub fn evaluate(expr: &str, vars: &mut dyn ArithVars) -> Result<i32, ArithError> {
    let toks = tokenize(expr)?;
    if toks.is_empty() {
        return Err(ArithError::MissingOperand);
    }
    let mut e = Eval { toks, i: 0, vars };
    let v = e.list()?;
    match e.peek() {
        None => Ok(v),
        Some(Tok::Op(")")) => Err(ArithError::Unbalanced),
        Some(_) => Err(ArithError::MissingOperator),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[derive(Default)]
    struct Vars(HashMap<String, String>);

    impl ArithVars for Vars {
        fn get(&self, name: &str) -> Option<String> {
            self.0.get(&name.to_uppercase()).cloned()
        }
        fn set(&mut self, name: &str, value: i32) {
            self.0.insert(name.to_uppercase(), value.to_string());
        }
    }

    fn eval(expr: &str) -> Result<i32, ArithError> {
        evaluate(expr, &mut Vars::default())
    }

    #[test]
    fn precedence_and_radixes() {
        assert_eq!(eval("7*(3+1)"), Ok(28));
        assert_eq!(eval("1+2*3-4/2"), Ok(5));
        assert_eq!(eval("0x10 + 010"), Ok(24));
        assert_eq!(eval("1<<4 | 1"), Ok(17));
        assert_eq!(eval("-7 % 3"), Ok(-1));
        assert_eq!(eval("!0 + ~0"), Ok(0));
        assert_eq!(eval("2147483647 + 1"), Ok(i32::MIN));
    }

    #[test]
    fn assignments_and_variables() {
        let mut v = Vars::default();
        assert_eq!(evaluate("a=5, b=a*2, a+=b", &mut v), Ok(15));
        assert_eq!(v.get("a").as_deref(), Some("15"));
        assert_eq!(evaluate("\"c=undefined+1\"", &mut v), Ok(1));
        v.set("t", 0);
        v.0.insert("T".into(), " 42 ".into());
        assert_eq!(evaluate("t*2", &mut v), Ok(84));
    }

    #[test]
    fn errors() {
        assert_eq!(eval("1/0"), Err(ArithError::DivideByZero));
        assert_eq!(ArithError::DivideByZero.code(), 1073750993);
        assert_eq!(eval("1<<32"), Ok(0));
        assert_eq!(eval("(1+2"), Err(ArithError::Unbalanced));
        assert_eq!(eval("08"), Err(ArithError::InvalidNumber));
        assert_eq!(eval("1 2"), Err(ArithError::MissingOperator));
        assert_eq!(eval(""), Err(ArithError::MissingOperand));
        assert_eq!(eval("1+"), Err(ArithError::MissingOperand));
    }
}
