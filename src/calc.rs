//! Scientific calculator for the search field: a recursive-descent parser, no eval.
//! Ported from glass's Calculator.js. Angles are radians unless suffixed with `deg` or `°`.
//!
//! A query only counts as a calculation when it has an operator or a function call, so typing
//! an app name never shows a result; a leading `=` forces it (`=pi`, `=42`).

use std::f64::consts::{E, PI, TAU};

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Id(String),
    Op(char),
}

pub struct Answer {
    pub value: f64,
    pub text: String,
}

#[derive(Default)]
pub struct Calc {
    /// `ans` in an expression: the last result that was copied
    last: f64,
}

impl Calc {
    pub fn evaluate(&self, query: &str) -> Option<Answer> {
        let mut src = query.trim();
        let forced = src.starts_with('=');
        if forced {
            src = src[1..].trim();
        }
        if src.is_empty() {
            return None;
        }
        let tokens = tokenize(src)?;
        let mut p = Parser { tokens: &tokens, pos: 0, has_op: false, ans: self.last };
        let value = p.expr().ok()?;
        if p.pos != tokens.len() || (!forced && !p.has_op) || value.is_nan() {
            return None;
        }
        Some(Answer { value, text: format(value) })
    }

    pub fn remember(&mut self, value: f64) {
        self.last = value;
    }
}

fn tokenize(src: &str) -> Option<Vec<Tok>> {
    let c: Vec<char> = src.chars().collect();
    let n = c.len();
    let digit = |i: usize| i < n && c[i].is_ascii_digit();
    let mut out = Vec::new();
    let mut i = 0;
    while i < n {
        let ch = c[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        // 0x1F, 0b101
        if ch == '0' && i + 1 < n && (c[i + 1] == 'x' || c[i + 1] == 'b') {
            let radix = if c[i + 1] == 'x' { 16 } else { 2 };
            let mut j = i + 2;
            while j < n && c[j].is_digit(radix) {
                j += 1;
            }
            if j > i + 2 {
                let s: String = c[i + 2..j].iter().collect();
                out.push(Tok::Num(u64::from_str_radix(&s, radix).ok()? as f64));
                i = j;
                continue;
            }
        }
        // 12, 1_000, 3.5, .5, 2e10 (but "2e" alone is 2·e)
        if ch.is_ascii_digit() || (ch == '.' && digit(i + 1)) {
            let mut s = String::new();
            if ch == '.' {
                s.push('.');
                i += 1;
            } else {
                while i < n && (c[i].is_ascii_digit() || c[i] == '_') {
                    if c[i] != '_' {
                        s.push(c[i]);
                    }
                    i += 1;
                }
                if i < n && c[i] == '.' {
                    s.push('.');
                    i += 1;
                }
            }
            while digit(i) {
                s.push(c[i]);
                i += 1;
            }
            if i < n && (c[i] == 'e' || c[i] == 'E') {
                let mut j = i + 1;
                let mut exp = String::from("e");
                if j < n && (c[j] == '+' || c[j] == '-') {
                    exp.push(c[j]);
                    j += 1;
                }
                if digit(j) {
                    while digit(j) {
                        exp.push(c[j]);
                        j += 1;
                    }
                    s.push_str(&exp);
                    i = j;
                }
            }
            out.push(Tok::Num(s.parse().ok()?));
            continue;
        }
        if ch.is_ascii_alphabetic() || ch == '_' {
            let mut j = i;
            while j < n && (c[j].is_ascii_alphanumeric() || c[j] == '_') {
                j += 1;
            }
            out.push(Tok::Id(c[i..j].iter().collect::<String>().to_lowercase()));
            i = j;
            continue;
        }
        if matches!(ch, 'π' | 'τ' | 'φ' | '√') {
            out.push(Tok::Id(ch.to_string()));
            i += 1;
            continue;
        }
        if ch == '*' && i + 1 < n && c[i + 1] == '*' {
            out.push(Tok::Op('^'));
            i += 2;
            continue;
        }
        let op = match ch {
            '×' | '·' => '*',
            '÷' => '/',
            '−' => '-',
            '[' => '(',
            ']' => ')',
            other => other,
        };
        if !"+-*/%^!(),°".contains(op) {
            return None;
        }
        out.push(Tok::Op(op));
        i += 1;
    }
    Some(out)
}

type Res = Result<f64, ()>;

struct Parser<'a> {
    tokens: &'a [Tok],
    pos: usize,
    has_op: bool,
    ans: f64,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.tokens.get(self.pos)
    }

    fn is_op(&self, v: char) -> bool {
        self.peek() == Some(&Tok::Op(v))
    }

    fn is_id(&self, v: &str) -> bool {
        matches!(self.peek(), Some(Tok::Id(s)) if s == v)
    }

    /// a missing `)` at the very end is fine while typing
    fn close(&mut self) -> Result<(), ()> {
        if self.peek().is_none() {
            return Ok(());
        }
        if !self.is_op(')') {
            return Err(());
        }
        self.pos += 1;
        Ok(())
    }

    fn expr(&mut self) -> Res {
        let mut left = self.term()?;
        while self.is_op('+') || self.is_op('-') {
            let plus = self.is_op('+');
            self.pos += 1;
            let right = self.term()?;
            left = if plus { left + right } else { left - right };
            self.has_op = true;
        }
        Ok(left)
    }

    fn starts_operand(&self) -> bool {
        match self.peek() {
            Some(Tok::Num(_)) => true,
            Some(Tok::Id(s)) => s != "mod",
            Some(Tok::Op(c)) => *c == '(',
            None => false,
        }
    }

    fn term(&mut self) -> Res {
        let mut left = self.unary()?;
        loop {
            let op = if self.is_op('*') {
                '*'
            } else if self.is_op('/') {
                '/'
            } else if self.is_op('%') || self.is_id("mod") {
                '%'
            } else if self.starts_operand() {
                // implicit multiplication: 2pi, 3(4+1), 2 sqrt 2
                left *= self.unary()?;
                self.has_op = true;
                continue;
            } else {
                return Ok(left);
            };
            self.pos += 1;
            let right = self.unary()?;
            left = match op {
                '*' => left * right,
                '/' => left / right,
                _ => ((left % right) + right) % right,
            };
            self.has_op = true;
        }
    }

    fn unary(&mut self) -> Res {
        if self.is_op('-') {
            self.pos += 1;
            return Ok(-self.unary()?);
        }
        if self.is_op('+') {
            self.pos += 1;
            return self.unary();
        }
        self.power()
    }

    fn power(&mut self) -> Res {
        let base = self.postfix()?;
        if self.is_op('^') {
            self.pos += 1;
            self.has_op = true;
            return Ok(base.powf(self.unary()?));
        }
        Ok(base)
    }

    fn postfix(&mut self) -> Res {
        let mut v = self.primary()?;
        loop {
            if self.is_op('!') {
                self.pos += 1;
                v = factorial(v);
                self.has_op = true;
            } else if self.is_op('°')
                || ((self.is_id("deg") || self.is_id("degrees"))
                    && self.tokens.get(self.pos + 1) != Some(&Tok::Op('(')))
            {
                self.pos += 1;
                v = v.to_radians();
            } else {
                return Ok(v);
            }
        }
    }

    fn primary(&mut self) -> Res {
        let tok = self.peek().cloned().ok_or(())?;
        self.pos += 1;
        match tok {
            Tok::Num(v) => Ok(v),
            Tok::Op('(') => {
                let v = self.expr()?;
                self.close()?;
                Ok(v)
            }
            Tok::Id(name) => {
                if let Some((arity, f)) = function(&name) {
                    self.has_op = true;
                    let mut args = Vec::new();
                    if self.is_op('(') {
                        self.pos += 1;
                        if !self.is_op(')') {
                            args.push(self.expr()?);
                            while self.is_op(',') {
                                self.pos += 1;
                                args.push(self.expr()?);
                            }
                        }
                        self.close()?;
                    } else {
                        // "sin 30deg", "sqrt 2"
                        args.push(self.power()?);
                    }
                    let ok = match arity {
                        Arity::Exactly(k) => args.len() == k,
                        Arity::AtLeastOne => !args.is_empty(),
                    };
                    return if ok { Ok(f(&args)) } else { Err(()) };
                }
                match name.as_str() {
                    "pi" | "π" => Ok(PI),
                    "e" => Ok(E),
                    "tau" | "τ" => Ok(TAU),
                    "phi" | "φ" => Ok((1.0 + 5f64.sqrt()) / 2.0),
                    "ans" => Ok(self.ans),
                    _ => Err(()),
                }
            }
            Tok::Op(_) => Err(()),
        }
    }
}

enum Arity {
    Exactly(usize),
    AtLeastOne,
}

type Function = (Arity, fn(&[f64]) -> f64);

fn function(name: &str) -> Option<Function> {
    use Arity::*;
    let f: Function = match name {
        "sin" => (Exactly(1), |a| a[0].sin()),
        "cos" => (Exactly(1), |a| a[0].cos()),
        "tan" => (Exactly(1), |a| a[0].tan()),
        "asin" | "arcsin" => (Exactly(1), |a| a[0].asin()),
        "acos" | "arccos" => (Exactly(1), |a| a[0].acos()),
        "atan" | "arctan" => (Exactly(1), |a| a[0].atan()),
        "atan2" => (Exactly(2), |a| a[0].atan2(a[1])),
        "sinh" => (Exactly(1), |a| a[0].sinh()),
        "cosh" => (Exactly(1), |a| a[0].cosh()),
        "tanh" => (Exactly(1), |a| a[0].tanh()),
        "asinh" => (Exactly(1), |a| a[0].asinh()),
        "acosh" => (Exactly(1), |a| a[0].acosh()),
        "atanh" => (Exactly(1), |a| a[0].atanh()),
        "sqrt" | "√" => (Exactly(1), |a| a[0].sqrt()),
        "cbrt" => (Exactly(1), |a| a[0].cbrt()),
        "exp" => (Exactly(1), |a| a[0].exp()),
        "ln" => (Exactly(1), |a| a[0].ln()),
        // log(x) is base 10, log(x, b) is base b
        "log" => (AtLeastOne, |a| if a.len() > 1 { a[0].ln() / a[1].ln() } else { a[0].log10() }),
        "log10" => (Exactly(1), |a| a[0].log10()),
        "log2" => (Exactly(1), |a| a[0].log2()),
        "abs" => (Exactly(1), |a| a[0].abs()),
        "floor" => (Exactly(1), |a| a[0].floor()),
        "ceil" => (Exactly(1), |a| a[0].ceil()),
        "round" => (Exactly(1), |a| a[0].round()),
        "trunc" => (Exactly(1), |a| a[0].trunc()),
        "sign" => (Exactly(1), |a| if a[0] == 0.0 { 0.0 } else { a[0].signum() }),
        "gamma" => (Exactly(1), |a| gamma(a[0])),
        "fact" | "factorial" => (Exactly(1), |a| factorial(a[0])),
        "pow" => (Exactly(2), |a| a[0].powf(a[1])),
        "hypot" => (AtLeastOne, |a| a.iter().map(|x| x * x).sum::<f64>().sqrt()),
        "min" => (AtLeastOne, |a| a.iter().copied().fold(f64::INFINITY, f64::min)),
        "max" => (AtLeastOne, |a| a.iter().copied().fold(f64::NEG_INFINITY, f64::max)),
        "gcd" => (Exactly(2), |a| gcd(a[0], a[1])),
        "lcm" => (Exactly(2), |a| (a[0] * a[1]).abs() / gcd(a[0], a[1])),
        "ncr" => (Exactly(2), |a| ncr(a[0], a[1])),
        "npr" => (Exactly(2), |a| ncr(a[0], a[1]) * factorial(a[1])),
        "deg" => (Exactly(1), |a| a[0].to_degrees()),
        "rad" => (Exactly(1), |a| a[0].to_radians()),
        _ => return None,
    };
    Some(f)
}

#[allow(clippy::excessive_precision)] // the published coefficients, as in Calculator.js
const LANCZOS: [f64; 9] = [
    0.999_999_999_999_809_9,
    676.520_368_121_885_1,
    -1_259.139_216_722_402_8,
    771.323_428_777_653_1,
    -176.615_029_162_140_6,
    12.507_343_278_686_905,
    -0.138_571_095_265_720_12,
    9.984_369_578_019_571_6e-6,
    1.505_632_735_149_311_6e-7,
];

fn gamma(x: f64) -> f64 {
    if x < 0.5 {
        return PI / ((PI * x).sin() * gamma(1.0 - x));
    }
    let x = x - 1.0;
    let t = x + 7.5;
    let a = LANCZOS[0] + (1..9).map(|i| LANCZOS[i] / (x + i as f64)).sum::<f64>();
    (2.0 * PI).sqrt() * t.powf(x + 0.5) * (-t).exp() * a
}

fn factorial(n: f64) -> f64 {
    if n < 0.0 && n.fract() == 0.0 {
        return f64::NAN;
    }
    if n.fract() == 0.0 && n <= 170.0 {
        return (2..=n as u64).fold(1.0, |r, i| r * i as f64);
    }
    gamma(n + 1.0)
}

fn gcd(a: f64, b: f64) -> f64 {
    let (mut a, mut b) = (a.round().abs(), b.round().abs());
    while b != 0.0 {
        (a, b) = (b, a % b);
    }
    a
}

fn ncr(n: f64, k: f64) -> f64 {
    if k < 0.0 || k > n {
        return 0.0;
    }
    let k = k.min(n - k);
    let mut r = 1.0;
    let mut i = 1.0;
    while i <= k {
        r = r * (n - k + i) / i;
        i += 1.0;
    }
    r.round()
}

/// 14 significant digits, so 0.1+0.2 shows 0.3; exponent form for very large or tiny values
fn format(v: f64) -> String {
    if v.is_infinite() {
        return if v > 0.0 { "∞".into() } else { "-∞".into() };
    }
    if v == 0.0 {
        return "0".into();
    }
    let abs = v.abs();
    if !(1e-9..1e15).contains(&abs) {
        let s = format!("{v:.10e}");
        let (mantissa, exp) = s.split_once('e').unwrap();
        let mantissa = mantissa.trim_end_matches('0').trim_end_matches('.');
        return format!("{mantissa}e{exp}");
    }
    let rounded: f64 = format!("{v:.13e}").parse().unwrap();
    format!("{rounded}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eval(q: &str) -> Option<String> {
        Calc::default().evaluate(q).map(|a| a.text)
    }

    #[test]
    fn arithmetic() {
        assert_eq!(eval("1+2*3").as_deref(), Some("7"));
        assert_eq!(eval("0.1+0.2").as_deref(), Some("0.3"));
        assert_eq!(eval("2^10").as_deref(), Some("1024"));
        assert_eq!(eval("2**3**2").as_deref(), Some("512"));
        assert_eq!(eval("-3^2").as_deref(), Some("-9"));
        assert_eq!(eval("7 mod 3").as_deref(), Some("1"));
        assert_eq!(eval("-7 % 3").as_deref(), Some("2"));
        assert_eq!(eval("1_000 * 3").as_deref(), Some("3000"));
        assert_eq!(eval("0xff + 0b11").as_deref(), Some("258"));
        assert_eq!(eval("1e3 / 4").as_deref(), Some("250"));
        assert_eq!(eval("(1+2").as_deref(), Some("3"));
        assert_eq!(eval("6 ÷ 2 × 3").as_deref(), Some("9"));
    }

    #[test]
    fn functions_and_constants() {
        assert_eq!(eval("2pi").as_deref(), Some("6.2831853071796"));
        assert_eq!(eval("2e").as_deref(), Some("5.4365636569181"));
        assert_eq!(eval("sin 30deg").as_deref(), Some("0.5"));
        assert_eq!(eval("cos(180°)").as_deref(), Some("-1"));
        assert_eq!(eval("sqrt 16 + 1").as_deref(), Some("5"));
        assert_eq!(eval("log(8, 2)").as_deref(), Some("3"));
        assert_eq!(eval("5!").as_deref(), Some("120"));
        assert_eq!(eval("ncr(5,2)").as_deref(), Some("10"));
        assert_eq!(eval("max(1, 9, 4)").as_deref(), Some("9"));
        assert_eq!(eval("2^100").as_deref(), Some("1.2676506002e30"));
        assert_eq!(eval("1/0").as_deref(), Some("∞"));
    }

    #[test]
    fn not_calculations() {
        assert_eq!(eval("firefox"), None);
        assert_eq!(eval("42"), None);
        assert_eq!(eval("pi"), None);
        assert_eq!(eval("e"), None);
        assert_eq!(eval("1 +"), None);
        assert_eq!(eval("0/0"), None);
        assert_eq!(eval("=pi").as_deref(), Some("3.1415926535898"));
        assert_eq!(eval("=42").as_deref(), Some("42"));
    }

    #[test]
    fn answer() {
        let mut c = Calc::default();
        c.remember(21.0);
        assert_eq!(c.evaluate("ans*2").map(|a| a.text).as_deref(), Some("42"));
    }
}
