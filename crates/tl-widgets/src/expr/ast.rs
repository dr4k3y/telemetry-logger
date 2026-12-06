//! The formula tree and its evaluation.

use std::fmt::{self, Write as _};

use crate::source::Source;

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
