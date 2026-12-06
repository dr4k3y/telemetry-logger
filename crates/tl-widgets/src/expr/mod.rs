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

mod ast;
mod lex;
mod parse;
#[cfg(test)]
mod tests;

pub use ast::{BinOp, Expr, Func, ParseError};
pub(crate) use lex::is_identifier;
pub use parse::{MAX_DEPTH, MAX_NODES, parse};
