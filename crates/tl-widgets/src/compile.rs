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
mod tests {
    use super::*;
    use crate::expr::MAX_DEPTH;
    use crate::widget::{Computed, Element, ElementKind};

    fn computed(list: &[(&str, &str)]) -> Vec<Computed> {
        list.iter()
            .map(|(n, f)| Computed {
                name: n.to_string(),
                formula: f.to_string(),
            })
            .collect()
    }

    fn value_of(source: Source) -> Element {
        Element {
            rect: Default::default(),
            kind: ElementKind::Value {
                source,
                format: Default::default(),
                px: 16.0,
                bold: false,
                align: Default::default(),
                color: crate::Rgb::WHITE,
                thresholds: Vec::new(),
            },
        }
    }

    fn widget(list: &[(&str, &str)]) -> Widget {
        Widget {
            computed: computed(list),
            ..Widget::default()
        }
    }

    fn names(c: &CompiledWidget) -> Vec<&str> {
        c.order().iter().map(|(n, _)| n.as_str()).collect()
    }

    fn failed(errors: &[CompileError]) -> Vec<&str> {
        errors.iter().map(|e| e.channel.as_str()).collect()
    }

    #[test]
    fn valid_channels_compile() {
        let w = widget(&[
            ("balance", "throttle - brake"),
            ("pct", "rpm / max_rpm * 100"),
        ]);
        let (c, errors) = w.compile();
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(names(&c), ["balance", "pct"]);
        let get = |s: &Source| match s {
            Source::Common(CommonChannel::Throttle) => Some(0.75),
            Source::Common(CommonChannel::Brake) => Some(0.25),
            _ => None,
        };
        assert_eq!(c.order()[0].1.eval(&get), Some(0.5));
        assert_eq!(c.order()[1].1.eval(&get), None);
    }

    #[test]
    fn empty_widget() {
        let (c, errors) = Widget::default().compile();
        assert!(c.order().is_empty());
        assert!(errors.is_empty());
        assert!(c.leaf_sources(&Widget::default()).is_empty());
    }

    #[test]
    fn chain_is_ordered_dependencies_first() {
        // Listed in the worst order: c uses b, b uses a.
        let w = widget(&[("c", "b * 2"), ("b", "a + 1"), ("a", "rpm")]);
        let (compiled, errors) = w.compile();
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(names(&compiled), ["a", "b", "c"]);

        // Evaluating in order gives the right answer.
        let mut values: Vec<(String, f32)> = Vec::new();
        for (name, e) in compiled.order() {
            let get = |s: &Source| match s {
                Source::Common(CommonChannel::Rpm) => Some(10.0),
                Source::Computed(n) => values.iter().find(|(k, _)| k == n).map(|(_, v)| *v),
                _ => None,
            };
            let v = e.eval(&get).unwrap();
            values.push((name.clone(), v));
        }
        assert_eq!(values.last().unwrap().1, 22.0);
    }

    #[test]
    fn original_order_is_kept_when_possible() {
        let w = widget(&[("x", "rpm"), ("y", "speed"), ("z", "x + y")]);
        let (c, errors) = w.compile();
        assert!(errors.is_empty());
        assert_eq!(names(&c), ["x", "y", "z"]);
    }

    #[test]
    fn syntax_error_has_a_column() {
        let w = widget(&[("good", "rpm"), ("bad", "rpm + * 2")]);
        let (c, errors) = w.compile();
        assert_eq!(names(&c), ["good"]);
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].channel, "bad");
        assert_eq!(errors[0].column, Some(6));
        assert_eq!(
            errors[0].to_string(),
            "bad: at character 7: expected a value, found '*'"
        );
    }

    #[test]
    fn dependents_of_invalid_channels_are_dropped() {
        let w = widget(&[
            ("a", "rpm +"),
            ("b", "a * 2"),
            ("c", "b + 1"),
            ("d", "speed"),
        ]);
        let (c, errors) = w.compile();
        assert_eq!(names(&c), ["d"]);
        assert_eq!(failed(&errors), ["a", "b", "c"]);
        assert!(errors[1].message.contains("'a'"));
        assert!(errors[2].message.contains("'b'"));
    }

    #[test]
    fn unknown_computed_channel_is_reported() {
        let (c, errors) = widget(&[("a", "ghost + 1")]).compile();
        assert!(c.order().is_empty());
        assert_eq!(errors[0].message, "unknown name 'ghost'");
        assert_eq!(errors[0].column, Some(0));
    }

    #[test]
    fn cycles_are_rejected_and_every_member_reported() {
        let w = widget(&[
            ("a", "b + 1"),
            ("b", "a"),
            ("c", "a * 2"),
            ("self_ref", "self_ref + 1"),
            ("ok", "rpm"),
            ("x", "y"),
            ("y", "z"),
            ("z", "x"),
        ]);
        let (c, errors) = w.compile();
        assert_eq!(names(&c), ["ok"]);
        assert_eq!(failed(&errors), ["a", "b", "c", "self_ref", "x", "y", "z"]);
        let in_cycle = |name: &str| {
            errors
                .iter()
                .find(|e| e.channel == name)
                .unwrap()
                .message
                .contains("part of a circular")
                && errors
                    .iter()
                    .find(|e| e.channel == name)
                    .unwrap()
                    .message
                    .starts_with("it is part")
        };
        for name in ["a", "b", "self_ref", "x", "y", "z"] {
            assert!(in_cycle(name), "{name}");
        }
        // c is only behind the cycle.
        assert!(!in_cycle("c"));
    }

    #[test]
    fn name_clashes_are_rejected() {
        let w = widget(&[
            ("rpm", "speed"),
            ("delta", "speed"),
            ("abs", "speed"),
            ("max", "speed"),
            ("fine", "speed"),
        ]);
        let (c, errors) = w.compile();
        assert_eq!(names(&c), ["fine"]);
        assert_eq!(failed(&errors), ["rpm", "delta", "abs", "max"]);
        assert!(errors[0].message.contains("common channel"));
        assert!(errors[1].message.contains("timing value"));
        assert!(errors[2].message.contains("function"));
    }

    #[test]
    fn bad_and_duplicate_names_are_rejected() {
        let w = widget(&[
            ("", "1"),
            ("two words", "1"),
            ("1st", "1"),
            ("dup", "1"),
            ("dup", "2"),
            ("fine", "3"),
        ]);
        let (c, errors) = w.compile();
        assert_eq!(names(&c), ["fine"]);
        assert_eq!(failed(&errors), ["", "two words", "1st", "dup", "dup"]);
        assert!(errors[3].message.contains("more than one"));
    }

    #[test]
    fn depth_limit_is_reported() {
        let deep = format!(
            "{}1{}",
            "(".repeat(MAX_DEPTH + 1),
            ")".repeat(MAX_DEPTH + 1)
        );
        let ok = format!("{}1{}", "(".repeat(MAX_DEPTH), ")".repeat(MAX_DEPTH));
        let w = widget(&[("deep", &deep), ("ok", &ok)]);
        let (c, errors) = w.compile();
        assert_eq!(names(&c), ["ok"]);
        assert_eq!(failed(&errors), ["deep"]);
        assert!(errors[0].message.contains("too deeply"));
    }

    #[test]
    fn leaf_sources_expand_computed_channels() {
        let load = Source::Channel {
            game: "acr".into(),
            name: "wheel_load FL".into(),
        };
        let mut w = widget(&[
            ("a", "rpm / max_rpm"),
            ("b", "a * {acr:wheel_load FL} + rpm"),
            ("c", "b - delta"),
            ("broken", "rpm +"),
            ("unused", "fuel"),
        ]);
        w.elements = vec![
            value_of(Source::Computed("c".into())),
            value_of(Source::Common(CommonChannel::Speed)),
            value_of(Source::Computed("a".into())),
            value_of(Source::Computed("broken".into())),
            value_of(Source::Computed("missing".into())),
            value_of(Source::Common(CommonChannel::Rpm)),
        ];
        let (compiled, errors) = w.compile();
        assert_eq!(failed(&errors), ["broken"]);
        let leaves = compiled.leaf_sources(&w);
        assert_eq!(
            leaves,
            vec![
                Source::Common(CommonChannel::Rpm),
                Source::Common(CommonChannel::MaxRpm),
                load,
                Source::Timing(TimingValue::Delta),
                Source::Common(CommonChannel::Speed),
            ]
        );
        assert!(!leaves.iter().any(|s| matches!(s, Source::Computed(_))));
    }
}
