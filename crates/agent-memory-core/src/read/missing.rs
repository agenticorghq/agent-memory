//! Which of a question's words that no memory has are worth naming as missing
//! (`unmatched_terms` and the `NOT IN MEMORY` line). "Phone" and "dentist" say what memory lacks;
//! "what", "is" and "of" don't, in English, Spanish or Portuguese. Only the report changes: the
//! search takes every word.

use crate::model::feedback::STOP;
use crate::read::lexical::Term;
use crate::text::fts::{self, FtsToken};

/// English grammar and filler words that [`STOP`] doesn't have. `STOP` itself stays as it is:
/// feedback marks store hashes of what it leaves.
#[rustfmt::skip]
const ENGLISH: &[&str] = &[
    "after", "again", "also", "another", "because", "before", "between", "both", "during", "each", "either", "ever", "every",
    "few", "hers", "herself", "himself", "his", "itself", "let", "many", "more", "most", "much", "myself", "neither", "nor",
    "now", "only", "other", "ours", "ourselves", "own", "same", "since", "still", "such", "theirs", "themselves", "until",
    "whether", "while", "yet", "yours", "yourself",
];

/// Spanish and Portuguese grammar and filler words, without diacritics. A question is taken to be in
/// Spanish or Portuguese when it has one of these, a `¿` or `¡`, or a word with an accent ("é",
/// "gráficos") that isn't a name.
#[rustfmt::skip]
const ROMANCE: &[&str] = &[
    "adonde", "agora", "ahora", "ainda", "algo", "alguem", "alguien", "algum", "alguma", "algumas", "algun", "alguna",
    "algunas", "alguno", "algunos", "alguns", "antes", "aonde", "aquel", "aquela", "aquele", "aquella", "aquilo", "aun", "cada",
    "como", "cual", "cuales", "cuando", "cuanta", "cuantas", "cuanto", "cuantos", "cuja", "cujo", "cuya", "cuyo", "de", "debe",
    "debo", "dela", "delas", "dele", "deles", "depois", "desde", "despues", "dessa", "desse", "desta", "deste", "deve", "devo",
    "diga", "dime", "disso", "disto", "donde", "dum", "duma", "el", "ela", "elas", "ele", "eles", "ella", "ellas", "ellos",
    "entre", "eram", "eran", "esa", "esas", "ese", "eso", "esos", "essa", "essas", "esse", "esses", "esta", "estaba", "estaban",
    "estamos", "estan", "estao", "estar", "estas", "estava", "estavam", "este", "esto", "estos", "estou", "estoy", "foi",
    "foram", "fue", "fueron", "hasta", "hemos", "isso", "isto", "las", "lhe", "los", "mais", "meu", "meus", "minha", "minhas",
    "mis", "mucha", "muchas", "mucho", "muchos", "muita", "muitas", "muito", "muitos", "muy", "nao", "nela", "nele", "nessa",
    "nesse", "nesta", "neste", "nisso", "nisto", "nos", "nosotros", "nossa", "nossas", "nosso", "nossos", "nuestra", "nuestras",
    "nuestro", "nuestros", "o", "onde", "otra", "otras", "otro", "otros", "outra", "outras", "outro", "outros", "para", "pela",
    "pelas", "pelo", "pelos", "pero", "pode", "podem", "podemos", "por", "porque", "posso", "puede", "pueden", "puedo", "quais",
    "qual", "quando", "quanta", "quantas", "quanto", "quantos", "que", "quem", "quien", "quienes", "sabe", "sabes", "sao",
    "seu", "seus", "sobre", "somos", "sou", "soy", "sua", "suas", "sus", "tambem", "tambien", "tao", "tem", "tengo", "tenho",
    "teu", "tiene", "tienen", "tua", "tudo", "tus", "uma", "umas", "una", "unas", "unos", "uns", "usted", "ustedes", "vamos",
    "voce", "voces", "vou", "voy",
];

/// Spanish and Portuguese grammar words that are also English words, names or abbreviations ("son",
/// "sin", "sea", "os"): left out only of a question that is in Spanish or Portuguese.
#[rustfmt::skip]
const SHARED: &[&str] = &[
    "al", "ante", "ao", "aos", "ate", "com", "con", "da", "das", "del", "do", "dos", "e", "em", "en", "era", "es", "eu", "han",
    "hay", "ja", "la", "le", "les", "lo", "mas", "mi", "na", "nas", "nem", "ni", "num", "numa", "os", "ou", "se", "sea", "sem",
    "ser", "si", "sim", "sin", "solo", "son", "su", "te", "ti", "toda", "todas", "todo", "todos", "tu", "um", "un", "uno", "va",
    "vai", "van", "y", "ya", "yo",
];

/// What follows the apostrophe of an English contraction or possessive.
const ENDINGS: &[&str] = &["d", "ll", "m", "re", "s", "t", "ve"];

/// The words of `absent`, without the question's grammar and filler words.
pub(crate) fn words<'a>(query: &str, absent: impl IntoIterator<Item = &'a Term>) -> Vec<String> {
    let tokens = fts::unicode61(query);
    // A title or a shout capitalises every word, so then a capital says nothing about a name.
    let cased = tokens.iter().skip(1).any(|t| query[t.start..].starts_with(char::is_lowercase));
    let name = |t: &FtsToken| cased && is_name(query, t);
    let romance = query.contains(['¿', '¡'])
        || tokens
            .iter()
            .any(|t| !name(t) && (ROMANCE.contains(&t.text.as_str()) || !query[t.start..t.end].is_ascii()));
    let filler = |t: &FtsToken| {
        let listed = |list: &[&str]| list.contains(&t.text.as_str());
        is_contraction(query, t) || (!name(t) && (listed(STOP) || listed(ENGLISH) || listed(ROMANCE) || (romance && listed(SHARED))))
    };
    absent
        .into_iter()
        // A word written twice stays if one of the two says something ("May I" and "in May").
        .filter(|term| !tokens.iter().filter(|t| t.text == term.token).all(filler))
        .map(|term| term.written.clone())
        .collect()
}

/// "May" or "Will" inside a sentence, "IT" anywhere: written as a name is.
fn is_name(query: &str, t: &FtsToken) -> bool {
    let written = &query[t.start..t.end];
    let mut chars = written.chars();
    written != "I" && chars.next().is_some_and(char::is_uppercase) && (chars.any(char::is_uppercase) || !starts_sentence(query, t.start))
}

fn starts_sentence(query: &str, at: usize) -> bool {
    let opening = [' ', '\t', '"', '\'', '“', '‘', '«', '(', '[', '*', '_', '-', '>', '#', '¿', '¡'];
    let before = query[..at].trim_end_matches(opening);
    before.is_empty() || before.ends_with(['.', '?', '!', ':', ';', '\n', '\r'])
}

/// The "s" of "dentist's" and the "doesn" of "doesn't": `unicode61` splits at the apostrophe.
fn is_contraction(query: &str, t: &FtsToken) -> bool {
    let apostrophe = ['\'', '’'];
    let before = &query[..t.start];
    let ending = ENDINGS.contains(&t.text.as_str()) && before.strip_suffix(apostrophe).is_some_and(|b| b.ends_with(char::is_alphabetic));
    let negated = t.text.ends_with('n')
        && query[t.end..]
            .strip_prefix(apostrophe)
            .is_some_and(|after| after.starts_with(['t', 'T']));
    ending || negated
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::read::lexical::query_terms;

    /// What is named when no memory has any word of the question.
    fn named(query: &str) -> Vec<String> {
        words(query, &query_terms(query))
    }

    #[test]
    fn question_and_filler_words_say_nothing_about_what_is_missing() {
        assert_eq!(
            named("Which of these many drawers also holds more keys?"),
            ["drawers", "holds", "keys"]
        );
        assert_eq!(named("¿Cuáles son los horarios de la piscina?"), ["horarios", "piscina"]);
        assert_eq!(named("Você sabe quando é a reunião com o contador?"), ["reunião", "contador"]);
    }

    #[test]
    fn the_pieces_of_a_contraction_are_left_out() {
        assert_eq!(
            named("Why doesn't the dentist's line answer? I'm sure we've tried."),
            ["dentist", "line", "answer", "sure", "tried"]
        );
        assert_eq!(named("Where's Don, and why don’t they know O'Brien?"), ["Don", "O", "Brien"]);
    }

    /// `son`, `sin` or `sea` are words of Spanish or Portuguese grammar only in a question that is
    /// plainly in one of them.
    #[test]
    fn a_word_that_is_also_english_stays_in_an_english_question() {
        assert_eq!(named("Where does my son keep the sea chart?"), ["son", "keep", "sea", "chart"]);
        assert_eq!(named("son school todo os"), ["son", "school", "todo", "os"]);
        assert_eq!(named("¿Dónde está el mapa sin marcas?"), ["mapa", "marcas"]);
    }

    #[test]
    fn an_accent_or_an_opening_mark_shows_the_language_too() {
        assert_eq!(named("O forno é novo?"), ["forno", "novo"]);
        assert_eq!(named("O Osvaldo desligou a caldeira?"), ["Osvaldo", "desligou", "caldeira"]);
        assert_eq!(named("A onça era macho ou fêmea?"), ["onça", "macho", "fêmea"]);
        assert_eq!(named("¿La caldera, otra vez?"), ["caldera", "vez"]);
        assert_eq!(named("His keys were there before the move, and again now."), ["keys", "move"]);
    }

    #[test]
    fn a_capital_inside_a_sentence_marks_a_name() {
        assert_eq!(named("May I ask what Will does in May with IT?"), ["May", "ask", "Will", "IT"]);
        assert_eq!(
            named("Is Al in Los Angeles? When will he be back?"),
            ["Al", "Los", "Angeles", "back"]
        );
        // The first word of a sentence is capitalised whatever it is, and so is every word of a title.
        assert_eq!(named("Thanks. Where is it?\nWho has it?"), ["Thanks"]);
        assert_eq!(named("Where Is The Dentist"), ["Dentist"]);
    }
}
