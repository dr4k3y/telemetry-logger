//! Parser: turns the tokens of a formula into an expression tree.

use tl_analysis::CommonChannel;

use super::ast::{BinOp, Expr, Func, ParseError};
use super::lex::{Tok, Token, err, lex};
use crate::source::{Source, TimingValue};

/// Maximum nesting of parentheses, function calls and unary minus signs.
pub const MAX_DEPTH: usize = 16;
/// Maximum number of tree nodes in one formula. This keeps long chains such
/// as `a + a + a + ...` from becoming a stack problem for `eval` and `drop`.
pub const MAX_NODES: usize = 256;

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
