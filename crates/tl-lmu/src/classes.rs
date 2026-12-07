//! Le Mans Ultimate car classes.
//!
//! The class comes from the scoring frames (`VehicleScoring.vehicle_class`).
//! Its text varies, so [`normalise_class`] maps it to one of [`CLASSES`].
//! The car name is a fallback for files without a class: see
//! [`class_from_car`], which only answers for names that are clear.
//! Car lists: `docs/lmu-cars.md`.

/// Classes this module can return, in display order.
pub const CLASSES: &[&str] = &["Hypercar", "LMP2", "LMP3", "LMGT3", "GTE"];

/// Map a raw class string from the game to one of [`CLASSES`].
///
/// Letters and digits only, ignoring case and punctuation. Returns `None`
/// for anything else.
pub fn normalise_class(raw: &str) -> Option<&'static str> {
    let key: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect();

    if key.contains("HYPER") || key == "LMH" || key == "LMDH" {
        Some("Hypercar")
    } else if key.contains("LMP2") {
        Some("LMP2")
    } else if key.contains("LMP3") {
        Some("LMP3")
    } else if key.contains("LMGT3") || key.contains("GT3") {
        Some("LMGT3")
    } else if key.contains("GTE") {
        Some("GTE")
    } else {
        None
    }
}

/// Guess the class from the car name, for files without a class.
///
/// Only whole words count. `LMGT` must be the last word, because the
/// plain name of the LMGT3 car ends with it. Never guesses GTE or
/// Hypercar.
///
/// To add a car, check its name with `tl-dev info <file>` first.
pub fn class_from_car(car: &str) -> Option<&'static str> {
    let words: Vec<&str> = car
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();

    let has = |name: &str| words.iter().any(|w| w.eq_ignore_ascii_case(name));

    if has("LMP2") {
        Some("LMP2")
    } else if has("LMP3") {
        Some("LMP3")
    } else if has("LMGT3") || words.last().is_some_and(|w| w.eq_ignore_ascii_case("LMGT")) {
        Some("LMGT3")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalises_each_class() {
        assert_eq!(normalise_class("Hypercar"), Some("Hypercar"));
        assert_eq!(normalise_class("HYPER"), Some("Hypercar"));
        assert_eq!(normalise_class("LMH"), Some("Hypercar"));
        assert_eq!(normalise_class("LMDH"), Some("Hypercar"));
        assert_eq!(normalise_class("LMP2"), Some("LMP2"));
        assert_eq!(normalise_class("LMP2 ELMS"), Some("LMP2"));
        assert_eq!(normalise_class("LMP3"), Some("LMP3"));
        assert_eq!(normalise_class("LMGT3"), Some("LMGT3"));
        assert_eq!(normalise_class("GT3"), Some("LMGT3"));
        assert_eq!(normalise_class("GTE"), Some("GTE"));
        assert_eq!(normalise_class("LMGTE"), Some("GTE"));
    }

    #[test]
    fn normalise_ignores_case_and_punctuation() {
        assert_eq!(normalise_class("lm-gt3"), Some("LMGT3"));
        assert_eq!(normalise_class(" LMP-2 "), Some("LMP2"));
        assert_eq!(normalise_class("l.m.g.t.e"), Some("GTE"));
    }

    #[test]
    fn gte_and_lmgt3_do_not_match_each_other() {
        assert_eq!(normalise_class("LMGT3"), Some("LMGT3"));
        assert_eq!(normalise_class("LMGTE"), Some("GTE"));
        assert_eq!(normalise_class("GTE"), Some("GTE"));
        assert_eq!(normalise_class("GT3"), Some("LMGT3"));
        assert_eq!(class_from_car("Porsche 911 GT3 R"), None);
        assert_eq!(class_from_car("Ferrari 488 GTE Evo"), None);
    }

    #[test]
    fn normalise_unknown_is_none() {
        assert_eq!(normalise_class(""), None);
        assert_eq!(normalise_class("   "), None);
        assert_eq!(normalise_class("GT4"), None);
        assert_eq!(normalise_class("LMGT"), None);
        assert_eq!(normalise_class("Rally2"), None);
    }

    #[test]
    fn car_name_with_lmgt_last_word() {
        assert_eq!(
            class_from_car("Aston Martin Vantage AMR LMGT"),
            Some("LMGT3")
        );
        assert_eq!(class_from_car("Aston Martin Vantage AMR"), None);
    }

    #[test]
    fn car_name_with_class_words() {
        assert_eq!(class_from_car("ORECA 07 LMP2"), Some("LMP2"));
        assert_eq!(class_from_car("Ginetta LMP3"), Some("LMP3"));
        assert_eq!(class_from_car("Ford Mustang LMGT3"), Some("LMGT3"));
        assert_eq!(class_from_car("lmp2"), Some("LMP2"));
    }

    #[test]
    fn car_name_needs_whole_words() {
        assert_eq!(class_from_car("Mustang LMGT3Evo"), None);
        assert_eq!(class_from_car("LMGTX Car"), None);
        assert_eq!(class_from_car("LMGT Car"), None);
        assert_eq!(class_from_car("Ferrari 499P"), None);
    }

    #[test]
    fn car_name_empty_or_unknown() {
        assert_eq!(class_from_car(""), None);
        assert_eq!(class_from_car("   "), None);
        assert_eq!(class_from_car("Toyota GR010-Hybrid"), None);
    }
}
