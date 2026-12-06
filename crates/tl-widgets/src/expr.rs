//! Formulas for computed channels: parser, tree and evaluation.
//!
//! Grammar (whitespace is allowed between any two tokens):
//!
//! ```text
//! expr    = term { ("+" | "-") term }
//! term    = unary { ("*" | "/") unary }
//! unary   = "-" unary | primary
//! primary = NUMBER | NAME | BRACED | NAME "(" [ expr { "," expr } ] ")" | "(" expr ")"
//! NUMBER  = digits [ "." [ digits ] ] [ exponent ]  |  "." digits [ exponent ]
//! exponent = ("e" | "E") [ "+" | "-" ] digits
//! NAME    = ( letter | "_" ) { letter | digit | "_" }       (ASCII only)
//! BRACED  = "{" game ":" channel "}"                        (game channel)
//! ```
//!
//! A `NAME` that is not followed by `(` is looked up in this order: a
//! [`CommonChannel`] key, a [`TimingValue`] key, a computed channel of the
//! same widget. The functions are `abs(x)`, `min(a, b)`, `max(a, b)` and
//! `clamp(x, lo, hi)`. The text between the braces is split at the first `:`;
//! the channel name may contain spaces and colons but not `}`.

use std::fmt::{self, Write as _};

use tl_analysis::CommonChannel;

use crate::source::{Source, TimingValue};

/// Maximum nesting of parentheses, function calls and unary minus signs.
pub const MAX_DEPTH: usize = 16;
/// Maximum number of tree nodes in one formula. This keeps long chains such
/// as `a + a + a + ...` from becoming a stack problem for `eval` and `drop`.
pub const MAX_NODES: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
}

impl BinOp {
    fn symbol(self) -> char {
        match self {
            Self::Add => '+',
            Self::Sub => '-',
            Self::Mul => '*',
            Self::Div => '/',
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Func {
    Abs,
    Min,
    Max,
    Clamp,
}

impl Func {
    pub const ALL: [Func; 4] = [Self::Abs, Self::Min, Self::Max, Self::Clamp];

    pub fn name(self) -> &'static str {
        match self {
            Self::Abs => "abs",
            Self::Min => "min",
            Self::Max => "max",
            Self::Clamp => "clamp",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|f| f.name() == name)
    }

    /// Number of arguments the function takes.
    pub fn arity(self) -> usize {
        match self {
            Self::Abs => 1,
            Self::Min | Self::Max => 2,
            Self::Clamp => 3,
        }
    }
}

/// A parsed formula.
#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Const(f32),
    Source(Source),
    Neg(Box<Expr>),
    Bin(BinOp, Box<Expr>, Box<Expr>),
    Call(Func, Vec<Expr>),
}

/// A syntax or name error in a formula.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    /// 0-based index (in characters) of the place the error refers to. It is
    /// the length of the formula when the formula ends too early.
    pub column: usize,
    pub message: String,
}

impl fmt::Display for ParseError {
    /// Shows the column 1-based, as people count characters.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "at character {}: {}", self.column + 1, self.message)
    }
}

impl std::error::Error for ParseError {}

/// Parses `formula`. `computed_names` are the computed channels of the same
/// widget that the formula may refer to.
pub fn parse(formula: &str, computed_names: &[&str]) -> Result<Expr, ParseError> {
    let chars: Vec<char> = formula.chars().collect();
    let tokens = lex(&chars)?;
    if tokens.is_empty() {
        return err(0, "the formula is empty");
    }
    let mut p = Parser {
        tokens,
        pos: 0,
        end: chars.len(),
        depth: 0,
        nodes: 0,
        computed: computed_names,
    };
    let expr = p.expr()?;
    match p.tokens.get(p.pos) {
        None => Ok(expr),
        Some(t) if t.kind == Tok::RParen => err(t.col, "unmatched ')'"),
        Some(t) => err(
            t.col,
            format!("expected an operator, found {}", t.kind.describe()),
        ),
    }
}

impl Expr {
    /// Evaluates the formula. `get` returns the current value of a source.
    ///
    /// The result is `None` when a source has no value, on division by zero,
    /// when `clamp` gets `lo > hi`, and when any step gives NaN or infinity.
    /// It does not allocate.
    pub fn eval(&self, get: &dyn Fn(&Source) -> Option<f32>) -> Option<f32> {
        let v = match self {
            Self::Const(v) => *v,
            Self::Source(s) => get(s)?,
            Self::Neg(e) => -e.eval(get)?,
            Self::Bin(op, a, b) => {
                let a = a.eval(get)?;
                let b = b.eval(get)?;
                match op {
                    BinOp::Add => a + b,
                    BinOp::Sub => a - b,
                    BinOp::Mul => a * b,
                    BinOp::Div if b == 0.0 => return None,
                    BinOp::Div => a / b,
                }
            }
            Self::Call(func, args) => {
                let arg = |i: usize| args.get(i)?.eval(get);
                match func {
                    Func::Abs => arg(0)?.abs(),
                    Func::Min => arg(0)?.min(arg(1)?),
                    Func::Max => arg(0)?.max(arg(1)?),
                    Func::Clamp => {
                        let (x, lo, hi) = (arg(0)?, arg(1)?, arg(2)?);
                        if lo > hi {
                            return None;
                        }
                        x.max(lo).min(hi)
                    }
                }
            }
        };
        v.is_finite().then_some(v)
    }

    /// Appends the leaf sources of the formula to `out`, skipping any that
    /// are already there. Computed channels appear as [`Source::Computed`].
    pub fn sources(&self, out: &mut Vec<Source>) {
        match self {
            Self::Const(_) => {}
            Self::Source(s) => {
                if !out.contains(s) {
                    out.push(s.clone());
                }
            }
            Self::Neg(e) => e.sources(out),
            Self::Bin(_, a, b) => {
                a.sources(out);
                b.sources(out);
            }
            Self::Call(_, args) => args.iter().for_each(|a| a.sources(out)),
        }
    }

    /// The formula as text with as few parentheses as possible. Parsing the
    /// text gives the same tree back (for trees that [`parse`] can produce).
    pub fn to_formula(&self) -> String {
        let mut out = String::new();
        self.write_formula(&mut out);
        out
    }

    /// 1 for `+ -`, 2 for `* /`, 3 for unary minus, 4 for everything else.
    fn precedence(&self) -> u8 {
        match self {
            Self::Bin(BinOp::Add | BinOp::Sub, ..) => 1,
            Self::Bin(BinOp::Mul | BinOp::Div, ..) => 2,
            Self::Neg(_) => 3,
            _ => 4,
        }
    }

    fn write_formula(&self, out: &mut String) {
        match self {
            Self::Const(v) => {
                let _ = write!(out, "{v}");
            }
            Self::Source(s) => match s {
                Source::Common(c) => out.push_str(c.key()),
                Source::Timing(t) => out.push_str(t.key()),
                Source::Computed(n) => out.push_str(n),
                Source::Channel { game, name } => {
                    let _ = write!(out, "{{{game}:{name}}}");
                }
            },
            Self::Neg(e) => {
                out.push('-');
                e.write_child(out, e.precedence() < 3);
            }
            Self::Bin(op, a, b) => {
                let p = self.precedence();
                a.write_child(out, a.precedence() < p);
                let _ = write!(out, " {} ", op.symbol());
                // Operators are left associative: `a - (b - c)` needs the
                // parentheses, `(a - b) - c` does not.
                b.write_child(out, b.precedence() <= p);
            }
            Self::Call(func, args) => {
                out.push_str(func.name());
                out.push('(');
                for (i, a) in args.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    a.write_formula(out);
                }
                out.push(')');
            }
        }
    }

    fn write_child(&self, out: &mut String, parens: bool) {
        if parens {
            out.push('(');
        }
        self.write_formula(out);
        if parens {
            out.push(')');
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f32),
    Name(String),
    Channel(Source),
    Plus,
    Minus,
    Star,
    Slash,
    LParen,
    RParen,
    Comma,
}

impl Tok {
    fn describe(&self) -> String {
        match self {
            Self::Num(_) => "a number".to_string(),
            Self::Name(n) => format!("the name '{n}'"),
            Self::Channel(_) => "a game channel".to_string(),
            Self::Plus => "'+'".to_string(),
            Self::Minus => "'-'".to_string(),
            Self::Star => "'*'".to_string(),
            Self::Slash => "'/'".to_string(),
            Self::LParen => "'('".to_string(),
            Self::RParen => "')'".to_string(),
            Self::Comma => "','".to_string(),
        }
    }
}

struct Token {
    kind: Tok,
    col: usize,
}

fn err<T>(column: usize, message: impl Into<String>) -> Result<T, ParseError> {
    Err(ParseError {
        column,
        message: message.into(),
    })
}

/// Whether `name` can be used as a computed channel name in formulas.
pub(crate) fn is_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(is_name_start) && chars.all(is_name_char)
}

fn is_name_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_'
}

fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn lex(chars: &[char]) -> Result<Vec<Token>, ParseError> {
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let col = i;
        let kind = match c {
            _ if c.is_whitespace() => {
                i += 1;
                continue;
            }
            '+' => Tok::Plus,
            '-' => Tok::Minus,
            '*' => Tok::Star,
            '/' => Tok::Slash,
            '(' => Tok::LParen,
            ')' => Tok::RParen,
            ',' => Tok::Comma,
            '{' => {
                let Some(len) = chars[i + 1..].iter().position(|&c| c == '}') else {
                    return err(col, "missing '}' after the game channel");
                };
                let inner: String = chars[i + 1..i + 1 + len].iter().collect();
                let Some((game, name)) = inner.split_once(':') else {
                    return err(
                        col,
                        "a game channel needs the game id first, like {acr:wheel_load FL}",
                    );
                };
                if game.is_empty() {
                    return err(col, "the game id before ':' is empty");
                }
                if name.is_empty() {
                    return err(col, "the channel name after ':' is empty");
                }
                tokens.push(Token {
                    kind: Tok::Channel(Source::Channel {
                        game: game.to_string(),
                        name: name.to_string(),
                    }),
                    col,
                });
                i += len + 2;
                continue;
            }
            _ if c.is_ascii_digit() || (c == '.' && next_is_digit(chars, i + 1)) => {
                let (v, end) = lex_number(chars, i)?;
                tokens.push(Token {
                    kind: Tok::Num(v),
                    col,
                });
                i = end;
                continue;
            }
            _ if is_name_start(c) => {
                let end = chars[i..]
                    .iter()
                    .position(|&c| !is_name_char(c))
                    .map_or(chars.len(), |n| i + n);
                tokens.push(Token {
                    kind: Tok::Name(chars[i..end].iter().collect()),
                    col,
                });
                i = end;
                continue;
            }
            _ => return err(col, format!("unexpected character '{c}'")),
        };
        tokens.push(Token { kind, col });
        i += 1;
    }
    Ok(tokens)
}

fn next_is_digit(chars: &[char], i: usize) -> bool {
    chars.get(i).is_some_and(|c| c.is_ascii_digit())
}

/// Reads a number starting at `start`; returns it and the index after it.
fn lex_number(chars: &[char], start: usize) -> Result<(f32, usize), ParseError> {
    let mut i = start;
    while next_is_digit(chars, i) {
        i += 1;
    }
    if chars.get(i) == Some(&'.') {
        i += 1;
        while next_is_digit(chars, i) {
            i += 1;
        }
    }
    if matches!(chars.get(i), Some('e' | 'E')) {
        let exp_col = i;
        i += 1;
        if matches!(chars.get(i), Some('+' | '-')) {
            i += 1;
        }
        if !next_is_digit(chars, i) {
            return err(exp_col, "the exponent needs digits, like 1e3");
        }
        while next_is_digit(chars, i) {
            i += 1;
        }
    }
    if chars.get(i).is_some_and(|&c| is_name_char(c)) {
        return err(i, "unexpected character after the number");
    }
    let text: String = chars[start..i].iter().collect();
    match text.parse::<f32>() {
        Ok(v) if v.is_finite() => Ok((v, i)),
        _ => err(start, format!("the number '{text}' is out of range")),
    }
}

struct Parser<'a> {
    tokens: Vec<Token>,
    pos: usize,
    /// Column to report when the formula ends too early.
    end: usize,
    depth: usize,
    nodes: usize,
    computed: &'a [&'a str],
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.tokens.get(self.pos).map(|t| &t.kind)
    }

    /// Column of the next token, or the end of the formula.
    fn here(&self) -> usize {
        self.tokens.get(self.pos).map_or(self.end, |t| t.col)
    }

    fn node(&mut self, col: usize) -> Result<(), ParseError> {
        self.nodes += 1;
        if self.nodes > MAX_NODES {
            return err(
                col,
                format!("the formula is too long (over {MAX_NODES} parts)"),
            );
        }
        Ok(())
    }

    fn enter(&mut self, col: usize) -> Result<(), ParseError> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return err(
                col,
                format!("the formula nests too deeply (over {MAX_DEPTH} levels)"),
            );
        }
        Ok(())
    }

    fn expr(&mut self) -> Result<Expr, ParseError> {
        let mut left = self.term()?;
        loop {
            let op = match self.peek() {
                Some(Tok::Plus) => BinOp::Add,
                Some(Tok::Minus) => BinOp::Sub,
                _ => return Ok(left),
            };
            let col = self.here();
            self.pos += 1;
            let right = self.term()?;
            self.node(col)?;
            left = Expr::Bin(op, Box::new(left), Box::new(right));
        }
    }

    fn term(&mut self) -> Result<Expr, ParseError> {
        let mut left = self.unary()?;
        loop {
            let op = match self.peek() {
                Some(Tok::Star) => BinOp::Mul,
                Some(Tok::Slash) => BinOp::Div,
                _ => return Ok(left),
            };
            let col = self.here();
            self.pos += 1;
            let right = self.unary()?;
            self.node(col)?;
            left = Expr::Bin(op, Box::new(left), Box::new(right));
        }
    }

    fn unary(&mut self) -> Result<Expr, ParseError> {
        if self.peek() == Some(&Tok::Minus) {
            let col = self.here();
            self.pos += 1;
            self.enter(col)?;
            let inner = self.unary()?;
            self.depth -= 1;
            self.node(col)?;
            return Ok(Expr::Neg(Box::new(inner)));
        }
        self.primary()
    }

    fn primary(&mut self) -> Result<Expr, ParseError> {
        let col = self.here();
        let Some(token) = self.tokens.get(self.pos) else {
            return err(col, "expected a value, found the end of the formula");
        };
        let kind = token.kind.clone();
        self.pos += 1;
        match kind {
            Tok::Num(v) => {
                self.node(col)?;
                Ok(Expr::Const(v))
            }
            Tok::Channel(s) => {
                self.node(col)?;
                Ok(Expr::Source(s))
            }
            Tok::Name(name) if self.peek() == Some(&Tok::LParen) => self.call(&name, col),
            Tok::Name(name) => {
                let source = self.resolve(&name, col)?;
                self.node(col)?;
                Ok(Expr::Source(source))
            }
            Tok::LParen => {
                self.enter(col)?;
                let inner = self.expr()?;
                self.expect_close()?;
                self.depth -= 1;
                Ok(inner)
            }
            other => err(col, format!("expected a value, found {}", other.describe())),
        }
    }

    fn expect_close(&mut self) -> Result<(), ParseError> {
        if self.peek() == Some(&Tok::RParen) {
            self.pos += 1;
            return Ok(());
        }
        let found = self
            .peek()
            .map_or("the end of the formula".to_string(), Tok::describe);
        err(self.here(), format!("expected ')', found {found}"))
    }

    fn call(&mut self, name: &str, col: usize) -> Result<Expr, ParseError> {
        let Some(func) = Func::from_name(name) else {
            return err(
                col,
                format!("unknown function '{name}' (use abs, min, max or clamp)"),
            );
        };
        self.pos += 1; // the '('
        self.enter(col)?;
        let mut args = Vec::new();
        if self.peek() == Some(&Tok::RParen) {
            self.pos += 1;
        } else {
            loop {
                args.push(self.expr()?);
                if self.peek() == Some(&Tok::Comma) {
                    self.pos += 1;
                } else {
                    self.expect_close()?;
                    break;
                }
            }
        }
        self.depth -= 1;
        let n = func.arity();
        if args.len() != n {
            return err(
                col,
                format!(
                    "{name} takes {n} argument{}, found {}",
                    if n == 1 { "" } else { "s" },
                    args.len()
                ),
            );
        }
        self.node(col)?;
        Ok(Expr::Call(func, args))
    }

    fn resolve(&self, name: &str, col: usize) -> Result<Source, ParseError> {
        if let Some(c) = CommonChannel::from_key(name) {
            Ok(Source::Common(c))
        } else if let Some(t) = TimingValue::from_key(name) {
            Ok(Source::Timing(t))
        } else if self.computed.contains(&name) {
            Ok(Source::Computed(name.to_string()))
        } else if Func::from_name(name).is_some() {
            err(col, format!("'{name}' is a function, write {name}(...)"))
        } else {
            err(col, format!("unknown name '{name}'"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eval_with(formula: &str, get: &dyn Fn(&Source) -> Option<f32>) -> Option<f32> {
        parse(formula, &["mine"]).unwrap().eval(get)
    }

    fn calc(formula: &str) -> Option<f32> {
        eval_with(formula, &|_| None)
    }

    fn fail(formula: &str) -> ParseError {
        parse(formula, &["mine"]).unwrap_err()
    }

    #[test]
    fn precedence_and_grouping() {
        assert_eq!(calc("1 + 2 * 3"), Some(7.0));
        assert_eq!(calc("(1+2)*3"), Some(9.0));
        assert_eq!(calc("2 * 3 + 1"), Some(7.0));
        assert_eq!(calc("10 - 2 * 3"), Some(4.0));
    }

    #[test]
    fn operators_are_left_associative() {
        assert_eq!(calc("8 / 4 / 2"), Some(1.0));
        assert_eq!(calc("10 - 3 - 2"), Some(5.0));
        assert_eq!(calc("8 / (4 / 2)"), Some(4.0));
    }

    #[test]
    fn unary_minus() {
        assert_eq!(calc("-2 * -3"), Some(6.0));
        assert_eq!(calc("-(1 + 2)"), Some(-3.0));
        assert_eq!(calc("2 - -3"), Some(5.0));
        assert_eq!(calc("--4"), Some(4.0));
        assert_eq!(calc("-abs(-2)"), Some(-2.0));
    }

    #[test]
    fn number_forms() {
        assert_eq!(calc("3.6"), Some(3.6));
        assert_eq!(calc("100"), Some(100.0));
        assert_eq!(calc("1e3"), Some(1000.0));
        assert_eq!(calc("1E3"), Some(1000.0));
        assert_eq!(calc("2.5e-1"), Some(0.25));
        assert_eq!(calc("1e+2"), Some(100.0));
        assert_eq!(calc(".5"), Some(0.5));
        assert_eq!(calc("5."), Some(5.0));
    }

    #[test]
    fn bad_numbers() {
        assert_eq!(fail("1e").column, 1);
        assert_eq!(fail("1e+").column, 1);
        assert_eq!(fail("2rpm").column, 1);
        assert_eq!(fail("1e99").column, 0);
        assert_eq!(fail(".").column, 0);
    }

    #[test]
    fn whitespace_is_free() {
        assert_eq!(calc("  1\t+\n2  "), Some(3.0));
        assert_eq!(calc("abs ( -1 )"), Some(1.0));
        assert_eq!(calc("min( 1 , 2 )"), Some(1.0));
    }

    #[test]
    fn functions() {
        assert_eq!(calc("abs(-3.5)"), Some(3.5));
        assert_eq!(calc("min(3, 2)"), Some(2.0));
        assert_eq!(calc("max(3, 2)"), Some(3.0));
        assert_eq!(calc("clamp(5, 0, 3)"), Some(3.0));
        assert_eq!(calc("clamp(-5, 0, 3)"), Some(0.0));
        assert_eq!(calc("clamp(2, 0, 3)"), Some(2.0));
        assert_eq!(calc("max(1, min(5, 2 * 4)) + 1"), Some(6.0));
        // lo > hi has no sensible answer and must not panic.
        assert_eq!(calc("clamp(1, 3, 0)"), None);
    }

    #[test]
    fn argument_counts_are_checked() {
        let e = fail("abs(1, 2)");
        assert_eq!(e.column, 0);
        assert_eq!(e.message, "abs takes 1 argument, found 2");
        assert_eq!(fail("min(1)").message, "min takes 2 arguments, found 1");
        assert_eq!(fail("1 + clamp(1, 2)").column, 4);
        assert_eq!(fail("abs()").message, "abs takes 1 argument, found 0");
        assert!(fail("sqrt(4)").message.contains("unknown function 'sqrt'"));
        assert!(fail("rpm(4)").message.contains("unknown function 'rpm'"));
        assert!(fail("abs + 1").message.contains("is a function"));
    }

    #[test]
    fn names_resolve_in_order() {
        let e = parse("rpm + delta + mine + max_rpm", &["mine"]).unwrap();
        let mut s = Vec::new();
        e.sources(&mut s);
        assert_eq!(
            s,
            vec![
                Source::Common(CommonChannel::Rpm),
                Source::Timing(TimingValue::Delta),
                Source::Computed("mine".into()),
                Source::Common(CommonChannel::MaxRpm),
            ]
        );
        let e = fail("nothing + 1");
        assert_eq!(
            (e.column, e.message.as_str()),
            (0, "unknown name 'nothing'")
        );
        // A computed name that is not listed is unknown.
        assert!(parse("mine", &[]).is_err());
        // Names are case sensitive.
        assert!(parse("RPM", &[]).is_err());
    }

    #[test]
    fn game_channels_in_braces() {
        let e = parse("{acr:wheel_load FL} / 2", &[]).unwrap();
        let mut s = Vec::new();
        e.sources(&mut s);
        assert_eq!(
            s,
            vec![Source::Channel {
                game: "acr".into(),
                name: "wheel_load FL".into()
            }]
        );
        let e = parse("{lmu:a: b:c d}", &[]).unwrap();
        assert_eq!(
            e,
            Expr::Source(Source::Channel {
                game: "lmu".into(),
                name: "a: b:c d".into()
            })
        );
        let get = |s: &Source| match s {
            Source::Channel { name, .. } if name == "wheel_load FL" => Some(8.0),
            _ => None,
        };
        assert_eq!(
            parse("{acr:wheel_load FL} / 2", &[]).unwrap().eval(&get),
            Some(4.0)
        );
    }

    #[test]
    fn brace_errors() {
        let e = fail("1 + {wheel_load FL}");
        assert_eq!(e.column, 4);
        assert!(e.message.contains("game id"));
        assert!(e.message.contains("{acr:wheel_load FL}"));
        assert_eq!(fail("{acr:x").column, 0);
        assert_eq!(fail("{:x}").column, 0);
        assert_eq!(fail("{acr:}").column, 0);
        assert_eq!(fail("{}").column, 0);
    }

    #[test]
    fn error_columns() {
        let e = fail("rpm + * 2");
        assert_eq!(e.column, 6);
        assert_eq!(e.message, "expected a value, found '*'");
        assert_eq!(fail("rpm +").column, 5);
        assert_eq!(fail("rpm 2").column, 4);
        assert_eq!(fail("(rpm").column, 4);
        assert_eq!(fail("rpm)").column, 3);
        assert_eq!(fail("rpm $ 2").column, 4);
        assert_eq!(fail("abs(1 2)").column, 6);
        assert_eq!(fail("+ 1").column, 0);
        assert_eq!(fail("1 + unknown").column, 4);
        // Columns count characters, not bytes.
        assert_eq!(fail("\u{e9}").column, 0);
        assert_eq!(fail("1 + \u{e9}").column, 4);
        assert_eq!(fail("{acr:\u{e9}} + $").column, 10);
    }

    #[test]
    fn empty_formula() {
        assert_eq!(fail("").message, "the formula is empty");
        assert_eq!(fail("   ").column, 0);
    }

    #[test]
    fn division_by_zero_is_none() {
        assert_eq!(calc("1 / 0"), None);
        assert_eq!(calc("1 / (2 - 2)"), None);
        assert_eq!(calc("0 / 0"), None);
        assert_eq!(calc("1 / 4"), Some(0.25));
    }

    #[test]
    fn missing_source_is_none() {
        let e = parse("rpm * 2", &[]).unwrap();
        assert_eq!(e.eval(&|_| None), None);
        assert_eq!(e.eval(&|_| Some(3.0)), Some(6.0));
        // A missing value anywhere spoils the result, even when the
        // arithmetic would not need it.
        assert_eq!(parse("0 * rpm", &[]).unwrap().eval(&|_| None), None);
    }

    #[test]
    fn non_finite_is_none() {
        let e = parse("rpm + 1", &[]).unwrap();
        assert_eq!(e.eval(&|_| Some(f32::NAN)), None);
        assert_eq!(e.eval(&|_| Some(f32::INFINITY)), None);
        // Overflow in the middle of the formula.
        assert_eq!(calc("3e38 * 10 - 3e38 * 10"), None);
        assert_eq!(calc("max(3e38 * 10, 1)"), None);
        assert_eq!(calc("3e38 + 3e38"), None);
    }

    #[test]
    fn wrong_arity_trees_do_not_panic() {
        let e = Expr::Call(Func::Clamp, vec![Expr::Const(1.0)]);
        assert_eq!(e.eval(&|_| None), None);
    }

    #[test]
    fn sources_are_deduplicated() {
        let e = parse("rpm / max_rpm + rpm * {acr:x} - {acr:x}", &[]).unwrap();
        let mut s = Vec::new();
        e.sources(&mut s);
        assert_eq!(s.len(), 3);
        // Adds to what is already there.
        e.sources(&mut s);
        assert_eq!(s.len(), 3);
    }

    #[test]
    fn to_formula_uses_minimal_parentheses() {
        let f = |s: &str| parse(s, &["mine"]).unwrap().to_formula();
        assert_eq!(f("(1 + 2) * 3"), "(1 + 2) * 3");
        assert_eq!(f("1 + (2 * 3)"), "1 + 2 * 3");
        assert_eq!(f("((rpm))"), "rpm");
        assert_eq!(f("(1 - 2) - 3"), "1 - 2 - 3");
        assert_eq!(f("1 - (2 - 3)"), "1 - (2 - 3)");
        assert_eq!(f("1 + (2 + 3)"), "1 + (2 + 3)");
        assert_eq!(f("8/(4/2)"), "8 / (4 / 2)");
        assert_eq!(f("-(rpm + 1)"), "-(rpm + 1)");
        assert_eq!(f("-(-rpm)"), "--rpm");
        assert_eq!(f("-rpm * 2"), "-rpm * 2");
        assert_eq!(f("2 * -rpm"), "2 * -rpm");
        assert_eq!(f("clamp( rpm/2,0 ,max_rpm )"), "clamp(rpm / 2, 0, max_rpm)");
        assert_eq!(f("{acr:wheel_load FL}"), "{acr:wheel_load FL}");
    }

    #[test]
    fn formulas_round_trip() {
        let formulas = [
            "1 + 2 * 3",
            "(1 + 2) * 3",
            "8 / 4 / 2",
            "8 / (4 / 2)",
            "1 - (2 - 3) - (4 + 5)",
            "-2 * -3",
            "-(a_b + 1) / 3",
            "- - rpm",
            "2 - -3",
            "throttle - brake",
            "speed / 3.6",
            "rpm / max_rpm * 100",
            "clamp(rpm / max_rpm * 100, 0, 100)",
            "max(abs(delta), min(1e3, .5))",
            "{acr:wheel_load FL} + {lmu:tyre: temp} * mine",
            "((((rpm))))",
            "0.1 + 0.2",
            "123456789 * 0.000001",
            "1e-7 * 1e10",
            "(a_b)",
        ];
        for text in formulas {
            let names = ["mine", "a_b"];
            let first = parse(text, &names).unwrap_or_else(|e| panic!("{text}: {e}"));
            let printed = first.to_formula();
            let second = parse(&printed, &names).unwrap_or_else(|e| panic!("{printed}: {e}"));
            assert_eq!(first, second, "{text} -> {printed}");
            assert_eq!(printed, second.to_formula());
        }
    }

    #[test]
    fn depth_limit() {
        let nested = |n: usize| format!("{}1{}", "(".repeat(n), ")".repeat(n));
        assert!(parse(&nested(MAX_DEPTH), &[]).is_ok());
        let e = parse(&nested(MAX_DEPTH + 1), &[]).unwrap_err();
        assert_eq!(e.column, MAX_DEPTH);
        assert!(e.message.contains("too deeply"));
        // Function calls and unary minus count too.
        let calls = format!(
            "{}1{}",
            "abs(".repeat(MAX_DEPTH + 1),
            ")".repeat(MAX_DEPTH + 1)
        );
        assert!(parse(&calls, &[]).is_err());
        let minus = format!("{}1", "-".repeat(MAX_DEPTH + 1));
        assert!(parse(&minus, &[]).is_err());
        assert!(parse(&format!("{}1", "-".repeat(MAX_DEPTH)), &[]).is_ok());
        // Depth is released again after a group closes.
        let siblings = format!("{0} + {0}", nested(MAX_DEPTH));
        assert!(parse(&siblings, &[]).is_ok());
    }

    #[test]
    fn size_limit() {
        let chain = |n: usize| vec!["rpm"; n].join(" + ");
        // n leaves and n - 1 operators.
        assert!(parse(&chain(MAX_NODES / 2), &[]).is_ok());
        let e = parse(&chain(MAX_NODES), &[]).unwrap_err();
        assert!(e.message.contains("too long"));
    }

    #[test]
    fn identifiers() {
        assert!(is_identifier("a"));
        assert!(is_identifier("_x1"));
        assert!(!is_identifier(""));
        assert!(!is_identifier("1a"));
        assert!(!is_identifier("a b"));
        assert!(!is_identifier("\u{e9}"));
    }
}
