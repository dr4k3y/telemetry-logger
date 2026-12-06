//! Tests for the formula parser and evaluation.

use tl_analysis::CommonChannel;

use super::*;
use crate::source::{Source, TimingValue};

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
