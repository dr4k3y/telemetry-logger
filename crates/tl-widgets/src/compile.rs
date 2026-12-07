//! Checking and ordering the computed channels of a widget.

use std::fmt;

use tl_analysis::CommonChannel;

use crate::expr::{self, Expr, Func};
use crate::source::{Source, TimingValue};
use crate::widget::Widget;

/// A computed channel that cannot be used, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompileError {
    /// Name of the computed channel (as written in the widget).
    pub channel: String,
    /// 0-based character index into the formula, when the problem is at a
    /// place in the formula.
    pub column: Option<usize>,
    pub message: String,
}

impl fmt::Display for CompileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.column {
            Some(c) => write!(
                f,
                "{}: at character {}: {}",
                self.channel,
                c + 1,
                self.message
            ),
            None => write!(f, "{}: {}", self.channel, self.message),
        }
    }
}

impl std::error::Error for CompileError {}

/// The valid computed channels of a widget, parsed and in evaluation order.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CompiledWidget {
    order: Vec<(String, Expr)>,
    /// For each entry of `order`: the sources it needs, with computed
    /// channels expanded. Computed channels are never in these lists.
    leaves: Vec<Vec<Source>>,
}

impl CompiledWidget {
    /// The valid channels, dependencies first: evaluating them in this order
    /// means every [`Source::Computed`] they use already has a value.
    pub fn order(&self) -> &[(String, Expr)] {
        &self.order
    }

    /// Every source the elements of `widget` need, without duplicates and in
    /// order of first use. Computed channels are replaced by the sources
    /// their formulas use (all the way down), so the result has no
    /// [`Source::Computed`]. Computed channels that are not valid add nothing.
    pub fn leaf_sources(&self, widget: &Widget) -> Vec<Source> {
        let mut out: Vec<Source> = Vec::new();
        let mut add = |s: &Source| {
            if !out.contains(s) {
                out.push(s.clone());
            }
        };
        for s in widget.sources() {
            match &s {
                Source::Computed(name) => {
                    if let Some(i) = self.order.iter().position(|(n, _)| n == name) {
                        self.leaves[i].iter().for_each(&mut add);
                    }
                }
                _ => add(&s),
            }
        }
        out
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Invalid,
    Pending,
    Done,
}

/// Errors found so far, each with the index of the channel it belongs to.
type Found = Vec<(usize, CompileError)>;

impl Widget {
    /// Parses and checks the computed channels.
    ///
    /// Channels with a problem are left out of the result and described in
    /// the error list (in the order of `self.computed`). A channel is left
    /// out when:
    ///
    /// - its name is empty, not a valid name, a duplicate, or equal to a
    ///   common channel, a timing value or a function (`abs`, ...);
    /// - its formula has a syntax error, an unknown name (this includes a
    ///   computed channel that does not exist) or nests too deeply;
    /// - it is part of a circular reference (all channels of the cycle are
    ///   reported);
    /// - it uses a channel that is left out.
    pub fn compile(&self) -> (CompiledWidget, Vec<CompileError>) {
        let mut found = Found::new();
        let mut state = self.check_names(&mut found);
        let mut parsed = self.parse_formulas(&mut state, &mut found);
        let deps = self.dependencies(&parsed);
        let ready = self.order(&deps, &mut state, &mut found);
        self.report_cycles(&deps, &state, &mut found);
        let compiled = self.build(&ready, &mut parsed);
        found.sort_by_key(|(i, _)| *i);
        (compiled, found.into_iter().map(|(_, e)| e).collect())
    }

    /// Records an error for channel `i`.
    fn fail(&self, found: &mut Found, i: usize, column: Option<usize>, message: String) {
        found.push((
            i,
            CompileError {
                channel: self.computed[i].name.clone(),
                column,
                message,
            },
        ));
    }

    /// Name checks. Returns the state of every channel; a channel with a bad
    /// name is `Invalid`, the others are `Pending`.
    fn check_names(&self, found: &mut Found) -> Vec<State> {
        let mut state = vec![State::Pending; self.computed.len()];
        for (i, c) in self.computed.iter().enumerate() {
            let name = c.name.as_str();
            let problem = if !expr::is_identifier(name) {
                Some(
                    "the name must start with a letter or '_' and use only letters, digits and '_'",
                )
            } else if CommonChannel::from_key(name).is_some() {
                Some("the name is already used by a common channel")
            } else if TimingValue::from_key(name).is_some() {
                Some("the name is already used by a timing value")
            } else if Func::from_name(name).is_some() {
                Some("the name is a function name")
            } else if self.computed.iter().filter(|o| o.name == name).count() > 1 {
                Some("the name is used by more than one computed channel")
            } else {
                None
            };
            if let Some(p) = problem {
                self.fail(found, i, None, p.to_string());
                state[i] = State::Invalid;
            }
        }
        state
    }

    /// Parses the formulas. Only channels with a good name can be referred
    /// to. Returns the parsed formula of every channel that is still valid.
    fn parse_formulas(&self, state: &mut [State], found: &mut Found) -> Vec<Option<Expr>> {
        let names: Vec<&str> = (0..state.len())
            .filter(|&i| state[i] != State::Invalid)
            .map(|i| self.computed[i].name.as_str())
            .collect();
        let mut parsed: Vec<Option<Expr>> = Vec::with_capacity(state.len());
        for (i, c) in self.computed.iter().enumerate() {
            if state[i] == State::Invalid {
                parsed.push(None);
                continue;
            }
            match expr::parse(&c.formula, &names) {
                Ok(e) => parsed.push(Some(e)),
                Err(e) => {
                    self.fail(found, i, Some(e.column), e.message);
                    state[i] = State::Invalid;
                    parsed.push(None);
                }
            }
        }
        parsed
    }

    /// The computed channels each channel uses, as indices into
    /// `self.computed`.
    fn dependencies(&self, parsed: &[Option<Expr>]) -> Vec<Vec<usize>> {
        let mut deps: Vec<Vec<usize>> = vec![Vec::new(); parsed.len()];
        for (i, e) in parsed.iter().enumerate() {
            let Some(e) = e else { continue };
            let mut sources = Vec::new();
            e.sources(&mut sources);
            for s in sources {
                if let Source::Computed(name) = s
                    && let Some(j) = self.computed.iter().position(|c| c.name == name)
                {
                    deps[i].push(j);
                }
            }
        }
        deps
    }

    /// Orders the channels, dependencies first. Repeats over the channels
    /// until nothing changes: a channel is ready when all its dependencies
    /// are done, and invalid when one of them is invalid. Returns the ready
    /// channels in order. What stays `Pending` is in or behind a cycle; see
    /// [`Self::report_cycles`].
    fn order(&self, deps: &[Vec<usize>], state: &mut [State], found: &mut Found) -> Vec<usize> {
        let mut ready: Vec<usize> = Vec::new();
        loop {
            let mut changed = false;
            for i in 0..state.len() {
                if state[i] != State::Pending {
                    continue;
                }
                if let Some(&bad) = deps[i].iter().find(|&&j| state[j] == State::Invalid) {
                    let msg = format!(
                        "it uses the computed channel '{}', which is not valid",
                        self.computed[bad].name
                    );
                    self.fail(found, i, None, msg);
                    state[i] = State::Invalid;
                    changed = true;
                } else if deps[i].iter().all(|&j| state[j] == State::Done) {
                    state[i] = State::Done;
                    ready.push(i);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        ready
    }

    /// Cycle detection: reports every channel still `Pending`, which is
    /// either in a cycle or uses one.
    fn report_cycles(&self, deps: &[Vec<usize>], state: &[State], found: &mut Found) {
        for i in 0..state.len() {
            if state[i] != State::Pending {
                continue;
            }
            let message = if reaches(deps, state, i, i) {
                "it is part of a circular reference between computed channels"
            } else {
                "it uses a computed channel that is part of a circular reference"
            };
            self.fail(found, i, None, message.to_string());
        }
    }

    /// The result for the `ready` channels, with the sources of every
    /// channel expanded.
    fn build(&self, ready: &[usize], parsed: &mut [Option<Expr>]) -> CompiledWidget {
        let mut order: Vec<(String, Expr)> = Vec::with_capacity(ready.len());
        let mut leaves: Vec<Vec<Source>> = Vec::with_capacity(ready.len());
        for &i in ready {
            let Some(e) = parsed[i].take() else { continue };
            let mut direct = Vec::new();
            e.sources(&mut direct);
            let mut own: Vec<Source> = Vec::new();
            for s in direct {
                match &s {
                    Source::Computed(name) => {
                        // Dependencies come first in `order`, so they are
                        // already there.
                        if let Some(k) = order.iter().position(|(n, _)| n == name) {
                            for l in &leaves[k] {
                                if !own.contains(l) {
                                    own.push(l.clone());
                                }
                            }
                        }
                    }
                    _ => {
                        if !own.contains(&s) {
                            own.push(s);
                        }
                    }
                }
            }
            order.push((self.computed[i].name.clone(), e));
            leaves.push(own);
        }
        CompiledWidget { order, leaves }
    }
}

/// Whether `target` can be reached from `from` by following dependencies
/// through pending channels.
fn reaches(deps: &[Vec<usize>], state: &[State], from: usize, target: usize) -> bool {
    let mut seen = vec![false; deps.len()];
    let mut stack = vec![from];
    while let Some(i) = stack.pop() {
        for &j in &deps[i] {
            if j == target {
                return true;
            }
            if state[j] == State::Pending && !seen[j] {
                seen[j] = true;
                stack.push(j);
            }
        }
    }
    false
}

#[cfg(test)]
mod tests;
