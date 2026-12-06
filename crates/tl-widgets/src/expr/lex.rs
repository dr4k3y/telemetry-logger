//! Lexer: splits a formula into tokens.

use super::ast::ParseError;
use crate::source::Source;

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Tok {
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
    pub(super) fn describe(&self) -> String {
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

pub(super) struct Token {
    pub(super) kind: Tok,
    pub(super) col: usize,
}

pub(super) fn err<T>(column: usize, message: impl Into<String>) -> Result<T, ParseError> {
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

pub(super) fn lex(chars: &[char]) -> Result<Vec<Token>, ParseError> {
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
