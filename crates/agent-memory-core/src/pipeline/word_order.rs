//! Two statements with the same words in another order.

/// Whether one text has all the words of the other in another order: "Ada owes Ivar 40 euros", "Ivar owes Ada 40 euros".
/// Then only the order says what they mean, which so small a model reads poorly, so it can't tell that they say the same.
/// Not if a part of it only moved to the other end ("On Mondays we meet", "We meet on Mondays"), nor if most words are only in one.
pub(super) fn reordered(a: &str, b: &str) -> bool {
    let words = |text: &str| -> Vec<String> {
        let words = text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty());
        words.map(str::to_lowercase).collect()
    };
    let (mut few, mut many) = (words(a), words(b));
    if few.len() > many.len() {
        std::mem::swap(&mut few, &mut many);
    }
    if many.len() > 2 * few.len() {
        return false;
    }
    let moved = |i: usize| few[..i] == many[many.len() - i..] && few[i..] == many[..many.len() - i];
    if few.len() == many.len() && (1..few.len()).any(moved) {
        return false;
    }
    // Every word is looked for behind the one before it.
    let within = |few: &[String], many: &[String]| {
        let mut rest = many.iter();
        few.iter().all(|w| rest.any(|other| other == w))
    };
    if within(&few, &many) {
        return false;
    }
    few.sort_unstable();
    many.sort_unstable();
    within(&few, &many)
}

#[cfg(test)]
mod tests {
    use super::reordered;

    #[test]
    fn the_same_words_in_another_order_are_told_from_a_repeated_sentence() {
        for (a, b) in [
            ("Ada owes Ivar 40 euros.", "Ivar owes Ada 40 euros."),
            ("In August Ivar still covers for Ada.", "Ada covers for Ivar in August."),
            (
                "Usa Merle para las cartas y Tern para las facturas.",
                "Usa Tern para las cartas y Merle para las facturas.",
            ),
            ("Pin the parser to 2.0.1.", "Pin the parser to 2.1.0."),
            ("The gate is open from 2 to 4.", "The gate is open from 4 to 2."),
            ("Oil the hinges, then oil the locks.", "Oil the locks, then oil the hinges."),
        ] {
            assert!(reordered(a, b) && reordered(b, a), "{a} | {b}");
        }
        for (a, b) in [
            ("Ada owes Ivar 40 euros.", "ada owes ivar 40 euros"),
            ("For the diary: Ada owes Ivar 40 euros.", "Ada owes Ivar 40 euros."),
            ("Ada owes Ivar 50 euros.", "Ivar owes Ada 40 euros."),
            ("The desk is by the door.", "The desk is by the window."),
            ("", "Ada owes Ivar 40 euros."),
            ("On regatta days the gate stays open.", "The gate stays open on regatta days."),
            (
                "Every spring, the club paints the hulls.",
                "The club paints the hulls every spring.",
            ),
            (
                "The office is closed on Friday.",
                "Friday: is the office open? No, on that day it is closed, and also on the Monday after it.",
            ),
            // Missed, since the words are not all the same.
            ("The fox watches a heron.", "The heron watches the fox."),
        ] {
            assert!(!reordered(a, b) && !reordered(b, a), "{a} | {b}");
        }
    }
}
