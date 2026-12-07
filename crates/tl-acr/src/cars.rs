//! Car to class lookup. ACR shared memory has no class field, so the class is
//! derived from the car name in the recording header (`docs/acr-cars.md`).

/// Classes in display order.
pub const CLASSES: &[&str] = &[
    "H1", "H2", "H3", "B1", "B2", "A8", "K11", "WR", "R5", "Rally4", "Rally2", "S",
];

/// Rules: every word must be in the name. The first matching rule wins, so
/// more specific rules come first.
///
/// To add a car, run `tl-dev info <file>` to see the real name, then add a
/// rule with words that identify it (lowercase ASCII).
const RULES: &[(&[&str], &str)] = &[
    (&["delta", "s4", "evo2"], "S"),
    (&["italtecnica"], "S"),
    (&["delta", "s4"], "B1"),
    (&["integrale"], "A8"),
    (&["impreza"], "A8"),
    (&["037"], "B2"),
    (&["131"], "H1"),
    (&["stratos"], "H1"),
    (&["quattro"], "H1"),
    (&["alpine", "a110"], "H2"),
    (&["124"], "H2"),
    (&["mini", "cooper"], "H3"),
    (&["fulvia"], "H3"),
    (&["gta"], "H3"),
    (&["306"], "K11"),
    (&["206"], "WR"),
    (&["xsara"], "WR"),
    (&["polo"], "R5"),
    (&["208"], "Rally4"),
    (&["i20n"], "Rally2"),
    (&["fabia"], "Rally2"),
];

/// Class words that may appear in a car name on their own.
const CLASS_WORDS: &[(&str, &str)] = &[
    ("rally2", "Rally2"),
    ("rally4", "Rally4"),
    ("r5", "R5"),
    ("wrc", "WR"),
    ("h1", "H1"),
    ("h2", "H2"),
    ("h3", "H3"),
    ("a8", "A8"),
    ("k11", "K11"),
];

/// Class of a car name from the recording header, `None` if unknown.
pub fn class_of(car: &str) -> Option<&'static str> {
    let words = words_of(car);
    let has = |w: &str| words.iter().any(|x| x == w);
    if let Some((_, class)) = RULES.iter().find(|(need, _)| need.iter().all(|w| has(w))) {
        return Some(class);
    }
    CLASS_WORDS
        .iter()
        .find(|(w, _)| has(w))
        .map(|(_, class)| *class)
}

/// Lowercase words with diacritics folded and punctuation removed.
fn words_of(car: &str) -> Vec<String> {
    let folded: String = car
        .chars()
        .flat_map(char::to_lowercase)
        .map(|c| {
            let c = fold(c);
            if c.is_alphanumeric() { c } else { ' ' }
        })
        .collect();
    folded.split_whitespace().map(str::to_owned).collect()
}

/// Replaces common accented letters with their ASCII base.
fn fold(c: char) -> char {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ą' => 'a',
        'ç' | 'ć' | 'č' => 'c',
        'ď' => 'd',
        'è' | 'é' | 'ê' | 'ë' | 'ę' | 'ě' => 'e',
        'ì' | 'í' | 'î' | 'ï' => 'i',
        'ł' => 'l',
        'ñ' | 'ń' | 'ň' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' => 'o',
        'ř' => 'r',
        'š' | 'ś' => 's',
        'ť' => 't',
        'ù' | 'ú' | 'û' | 'ü' | 'ů' => 'u',
        'ý' | 'ÿ' => 'y',
        'ž' | 'ź' | 'ż' => 'z',
        _ => c,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn real_names() {
        assert_eq!(class_of("Skoda Fabia RS Rally2"), Some("Rally2"));
        assert_eq!(class_of("Hyundai i20N Rally2"), Some("Rally2"));
    }

    #[test]
    fn every_car_of_the_list() {
        let cars = [
            ("Mini Cooper S Gr.2", "H3"),
            ("Lancia Fulvia Coupé 1.6 HF Gr.4", "H3"),
            ("Alfa Romeo GTA 1300 Junior Gr.2", "H3"),
            ("Alpine A110 Group 4", "H2"),
            ("Fiat 124 Sport Abarth Rally 16V Gr.4", "H2"),
            ("Fiat 131 Abarth Gr.4", "H1"),
            ("Lancia Stratos Gr.4", "H1"),
            ("Audi Quattro Gr.4", "H1"),
            ("Lancia Rally 037 EVO 2 Gr.B", "B2"),
            ("Lancia Delta S4 Group B", "B1"),
            ("Lancia Delta HF Integrale EVO Gr.A", "A8"),
            ("Subaru Impreza S3 Group A", "A8"),
            ("Peugeot 306 Maxi Kit Car", "K11"),
            ("Peugeot 206 WRC", "WR"),
            ("Citroën Xsara WRC", "WR"),
            ("Volkswagen Polo GTI R5", "R5"),
            ("Peugeot 208 Rally4", "Rally4"),
            ("Hyundai i20N Rally2", "Rally2"),
            ("Lancia Delta S4 Evo2 Italtecnica", "S"),
            ("Škoda Fabia RS Rally2", "Rally2"),
        ];
        for (car, class) in cars {
            assert_eq!(class_of(car), Some(class), "{car}");
            assert!(CLASSES.contains(&class));
        }
    }

    #[test]
    fn class_words_alone() {
        assert_eq!(class_of("Some Rally2"), Some("Rally2"));
        assert_eq!(class_of("Some WRC"), Some("WR"));
        assert_eq!(class_of("Something K11"), Some("K11"));
    }

    #[test]
    fn unknown_names() {
        assert_eq!(class_of(""), None);
        assert_eq!(class_of("Group B"), None);
        assert_eq!(class_of("Gr.B"), None);
        assert_eq!(class_of("Unknown Car"), None);
    }

    #[test]
    fn case_and_punctuation_ignored() {
        assert_eq!(class_of("ŠKODA-FABIA_rs (rally2)"), Some("Rally2"));
        assert_eq!(class_of("lancia delta s4 EVO2"), Some("S"));
    }
}
