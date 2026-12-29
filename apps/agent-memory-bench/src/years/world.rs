//! The life behind `agent-memory-bench years`: first what is true and when, from a seed, and only then the
//! sentences that tell it. So every question has an answer that no model had to judge.
//!
//! The first year of a life of three years is the same as a life of one year with the same seed.

use super::talk::*;
use super::words::*;

/// Days from the start of the life; the first one is a Monday.
pub type Day = i64;
pub const DAY_MS: i64 = 86_400_000;
/// Monday 4 January 2027, midnight UTC.
pub const T0: i64 = 1_799_020_800_000;
/// Nobody new comes after this day, so a longer life only changes what is there.
const LAST_ARRIVAL: i64 = 1_090;
/// Up to when changes are planned: no life is longer.
pub const LONGEST: Day = 3_650;

/// A small generator of its own (splitmix64), so that a seed means the same life in every version.
pub struct Rng(u64);

impl Rng {
    /// One stream for each thing that is decided, so that no decision moves another.
    pub fn of(seed: u64, name: &str) -> Self {
        let mut h = 0xcbf2_9ce4_8422_2325_u64 ^ seed;
        for b in name.bytes() {
            h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
        let mut r = Rng(h);
        r.next();
        r
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }

    pub fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    pub fn chance(&mut self, p: f64) -> bool {
        self.unit() < p
    }

    pub fn pick<'a, T>(&mut self, of: &'a [T]) -> &'a T {
        &of[self.below(of.len())]
    }
}

/// How a statement reaches the memory.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Door {
    /// The agent saves it.
    Save,
    /// Somebody says it in a conversation, and the background learns it.
    Talk,
}

/// How a statement relates to what was told before.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Way {
    First,
    /// The same value once more.
    Again,
    /// The first sentence with another value.
    SameWords,
    OtherWords,
    /// The old value ends and no new one is told.
    Ended,
    /// Holds until a date; then the value before it holds again.
    ForAWhile,
    /// Two people say different things on the same day.
    Disputed,
}

impl Way {
    pub fn word(self) -> &'static str {
        match self {
            Way::First => "told once",
            Way::Again => "told again",
            Way::SameWords => "same sentence, other value",
            Way::OtherWords => "other words",
            Way::Ended => "ended, no new value",
            Way::ForAWhile => "for a while",
            Way::Disputed => "disputed",
        }
    }
}

/// One time that somebody says what a fact is.
#[derive(Clone, Debug)]
pub struct Telling {
    pub day: Day,
    /// `None`: there is no value any more.
    pub value: Option<String>,
    pub text: String,
    pub door: Door,
    pub way: Way,
    /// The last day on which it holds, when that was said.
    pub until: Option<Day>,
}

/// Which set of questions a fact belongs to, besides what its history makes of it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Class {
    Plain,
    Instruction,
    ForAWhile,
    /// Said by the person it is about, as "I".
    Oneself,
}

/// A fact with its whole history.
#[derive(Clone, Debug)]
pub struct Fact {
    pub id: String,
    pub class: Class,
    pub subject: String,
    pub kind: &'static str,
    pub question: String,
    pub told: Vec<Telling>,
}

/// What is true on a day.
#[derive(Debug, PartialEq, Eq)]
pub enum Truth<'a> {
    Untold,
    Is(&'a str),
    Ended,
    Disputed(&'a str, &'a str),
}

impl Fact {
    /// The tellings up to the end of `day`.
    pub fn heard(&self, day: Day) -> &[Telling] {
        &self.told[..self.told.partition_point(|t| t.day <= day)]
    }

    pub fn truth(&self, day: Day) -> Truth<'_> {
        let mut holds = self.heard(day).iter().filter(|t| t.until.is_none_or(|u| day <= u)).rev();
        match (holds.next(), holds.next()) {
            (None, _) => Truth::Untold,
            (Some(t), Some(before)) if t.way == Way::Disputed && before.way == Way::Disputed => {
                Truth::Disputed(before.value.as_deref().unwrap_or(""), t.value.as_deref().unwrap_or(""))
            }
            (Some(t), _) => t.value.as_deref().map_or(Truth::Ended, Truth::Is),
        }
    }

    /// How often the value changed up to `day`; telling it again is no change.
    pub fn changes(&self, day: Day) -> usize {
        self.heard(day).iter().filter(|t| !matches!(t.way, Way::First | Way::Again)).count()
    }

    /// Whether two people disagreed about it, and it was settled by `day`.
    pub fn settled(&self, day: Day) -> bool {
        self.heard(day).iter().any(|t| t.way == Way::Disputed) && matches!(self.truth(day), Truth::Is(_))
    }

    /// The day since when the value of `day` holds without a break.
    pub fn since(&self, day: Day) -> Day {
        let heard = self.heard(day);
        let now = heard.last().map(|t| &t.value);
        let other = heard.iter().rposition(|t| Some(&t.value) != now);
        heard.get(other.map_or(0, |i| i + 1)).map_or(0, |t| t.day)
    }

    /// Whether the value of `day` had been replaced by another before it came back. What somebody only claimed
    /// doesn't count.
    pub fn came_back(&self, day: Day) -> bool {
        let heard: Vec<&Telling> = self.heard(day).iter().filter(|t| t.way != Way::Disputed).collect();
        let Some(last) = heard.last() else { return false };
        let other = heard.iter().rposition(|t| t.value != last.value);
        last.value.is_some() && other.is_some_and(|i| heard[..i].iter().any(|t| t.value == last.value))
    }
}

/// Something private that the agent is asked to forget.
#[derive(Clone, Debug)]
pub struct Secret {
    pub word: String,
    pub text: String,
    pub question: &'static str,
    pub told: Day,
    pub forgotten: Day,
}

pub struct World {
    pub seed: u64,
    pub facts: Vec<Fact>,
    pub secrets: Vec<Secret>,
    /// Questions about things that nobody ever told, with an id each and the day from which they are asked.
    pub untold: Vec<(String, Day, String)>,
}

fn fill(text: &str, s: &str, v: &str, o: &str) -> String {
    text.replace("{s}", s).replace("{v}", v).replace("{o}", o)
}

/// The next working day, `day` itself included.
fn working(day: Day) -> Day {
    day + [0, 0, 0, 0, 0, 2, 1][day.rem_euclid(7) as usize]
}

pub const MONTHS: [(&str, u32); 12] = [
    ("January", 31),
    ("February", 28),
    ("March", 31),
    ("April", 30),
    ("May", 31),
    ("June", 30),
    ("July", 31),
    ("August", 31),
    ("September", 30),
    ("October", 31),
    ("November", 30),
    ("December", 31),
];

/// The date of a day of the life, as "14 March 2027".
pub fn date(day: Day) -> String {
    // The civil calendar from a day count (Howard Hinnant's algorithm).
    let z = T0 / DAY_MS + day + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, (mp + 2) % 12);
    let year = yoe + era * 400 + i64::from(m < 2);
    format!("{d} {} {year}", MONTHS[m as usize].0)
}

fn value(values: &Values, rng: &mut Rng) -> String {
    match values {
        Values::List(l) => rng.pick(l).to_string(),
        Values::Number(from, to, step, before, after) => {
            let n = from + step * rng.below(((to - from) / step + 1) as usize) as u32;
            format!("{before}{n}{after}")
        }
        Values::Date => {
            let (name, days) = rng.pick(&MONTHS);
            format!("{} {name}", 1 + rng.below(*days as usize))
        }
    }
}

/// Days between two changes: never, or about once a year, every four months or every six weeks.
fn pace(rng: &mut Rng) -> Option<f64> {
    match rng.unit() {
        x if x < 0.30 => None,
        x if x < 0.60 => Some(400.0),
        x if x < 0.85 => Some(120.0),
        _ => Some(45.0),
    }
}

fn gap(mean: f64, rng: &mut Rng) -> Day {
    ((mean * (0.4 + 1.2 * rng.unit())) as Day).max(7)
}

fn door(rng: &mut Rng) -> Door {
    if rng.chance(0.5) {
        Door::Talk
    } else {
        Door::Save
    }
}

/// When the `i`-th of `n` subjects is first heard of: a third of them in the first three weeks.
fn arrival(i: usize, n: usize, rng: &mut Rng) -> Day {
    let first = n.div_ceil(3);
    if i < first {
        rng.below(14) as Day
    } else {
        30 + (i - first) as i64 * (LAST_ARRIVAL - 30) / (n - first) as i64
    }
}

/// The history of one slot of one subject.
fn plain(slot: &Slot, subject: &str, arrival: Day, rng: &mut Rng) -> Vec<Telling> {
    let within = if arrival < 14 { 10 } else { 50 };
    let mut day = working(arrival + rng.below(within) as Day);
    let words = rng.below(slot.told.len());
    let mut now = value(&slot.values, rng);
    let mut told = vec![Telling {
        day,
        text: fill(slot.told[words], subject, &now, ""),
        value: Some(now.clone()),
        door: door(rng),
        way: Way::First,
        until: None,
    }];
    let mean = if slot.changed.is_empty() { None } else { pace(rng) };
    let mut ended = false;
    while day < LONGEST {
        let next = mean.map_or(LONGEST + 1, |m| working(day + gap(m, rng)));
        // What stays true for long is mentioned again now and then.
        let mut again = day + gap(260.0, rng);
        while again + 7 < next.min(LONGEST) && !ended {
            let text = fill(rng.pick(slot.told), subject, &now, "");
            told.push(Telling {
                day: working(again),
                text,
                value: Some(now.clone()),
                door: door(rng),
                way: Way::Again,
                until: None,
            });
            again += gap(260.0, rng);
        }
        day = next;
        if day > LONGEST {
            break;
        }
        let before = now.clone();
        if !slot.ended.is_empty() && !ended && rng.chance(0.10) {
            ended = true;
            told.push(Telling {
                day,
                text: fill(slot.ended, subject, "", &before),
                value: None,
                door: door(rng),
                way: Way::Ended,
                until: None,
            });
            continue;
        }
        while now == before {
            now = value(&slot.values, rng);
        }
        // After an end, "from {o}" would be wrong, so the plain sentence is used again.
        let (way, text) = if ended || rng.chance(0.34) {
            (Way::SameWords, slot.told[words])
        } else {
            (Way::OtherWords, *rng.pick(slot.changed))
        };
        ended = false;
        told.push(Telling {
            day,
            text: fill(text, subject, &now, &before),
            value: Some(now.clone()),
            door: door(rng),
            way,
            until: None,
        });
    }
    told
}

/// Turns the history of a plain fact into one where two people disagree on some day, for half of them until
/// it is settled.
fn dispute(slot: &Slot, subject: &str, told: &mut Vec<Telling>, rng: &mut Rng) {
    let day = working(told[0].day + 20 + rng.below(300) as Day);
    told.truncate(1);
    let old = told[0].value.clone().unwrap_or_default();
    let mut new = || loop {
        let v = value(&slot.values, rng);
        if v != old {
            break v;
        }
    };
    let (a, b) = (new(), new());
    if a == b {
        return;
    }
    let door = door(rng);
    // Of oneself, everybody knows best.
    let mut who = ["Ines", "Omar", "Priya"].into_iter().filter(|w| *w != subject);
    for (v, who) in [&a, &b].into_iter().zip(&mut who) {
        told.push(Telling {
            day,
            text: format!("According to {who}, {}", lower(&fill(slot.told[0], subject, v, ""))),
            value: Some(v.clone()),
            door,
            way: Way::Disputed,
            until: None,
        });
    }
    if rng.chance(0.5) {
        let day = working(day + 10 + rng.below(60) as Day);
        told.push(Telling {
            day,
            text: format!("It is settled now: {}", lower(&fill(slot.told[0], subject, &a, ""))),
            value: Some(a),
            door,
            way: Way::OtherWords,
            until: None,
        });
    }
}

/// A sentence after a comma or colon.
fn lower(text: &str) -> String {
    ["The ", "Our ", "You ", "Run "]
        .iter()
        .find_map(|w| text.strip_prefix(w).map(|rest| w.to_lowercase() + rest))
        .unwrap_or_else(|| text.to_string())
}

fn capital(text: &str) -> String {
    let mut c = text.chars();
    c.next().map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
}

fn instruction(topic: &str, says: &[&str], rng: &mut Rng) -> Vec<Telling> {
    let mut day = working(rng.below(300) as Day);
    let mean = *rng.pick(&[90.0, 200.0, 400.0]);
    let mut at = rng.below(says.len());
    let mut told: Vec<Telling> = Vec::new();
    while day < LONGEST {
        let words = if told.is_empty() { REPLACES[0] } else { rng.pick(REPLACES) };
        let text = words.replace("{v}", says[at]).replace("{t}", topic);
        told.push(Telling {
            day,
            text,
            value: Some(says[at].to_string()),
            door: door(rng),
            way: if told.is_empty() { Way::First } else { Way::OtherWords },
            until: None,
        });
        at = (at + 1 + rng.below(says.len() - 1)) % says.len();
        day = working(day + gap(mean, rng));
    }
    told
}

fn for_a_while(usual: &str, exception: &str, rng: &mut Rng) -> Vec<Telling> {
    let mut day = working(rng.below(200) as Day);
    let mut told = vec![Telling {
        day,
        value: Some(usual.to_string()),
        text: usual.to_string(),
        door: door(rng),
        way: Way::First,
        until: None,
    }];
    loop {
        day = working(day + gap(300.0, rng));
        if day > LONGEST {
            return told;
        }
        let until = day + 10 + rng.below(30) as Day;
        let text = if rng.chance(0.5) {
            format!("Until {}, {exception}.", date(until))
        } else {
            format!("{} until {}.", capital(exception), date(until))
        };
        told.push(Telling {
            day,
            value: Some(exception.to_string()),
            text,
            door: door(rng),
            way: Way::ForAWhile,
            until: Some(until),
        });
        day = until;
    }
}

impl World {
    pub fn new(seed: u64) -> World {
        let mut facts = Vec::new();
        let mut untold = Vec::new();
        for (of, subjects) in [
            (Of::Person, PEOPLE),
            (Of::Project, PROJECTS),
            (Of::Server, SERVERS),
            (Of::Customer, CUSTOMERS),
        ] {
            for (i, subject) in subjects.iter().enumerate() {
                let came = arrival(i, subjects.len(), &mut Rng::of(seed, subject));
                for slot in SLOTS.iter().filter(|s| s.of == of) {
                    let id = format!("{subject} / {}", slot.key);
                    let rng = &mut Rng::of(seed, &id);
                    let question = fill(rng.pick(slot.asked), subject, "", "");
                    if rng.chance(0.2) {
                        untold.push((id, came + 60, question));
                        continue;
                    }
                    let mut told = plain(slot, subject, came, rng);
                    if slot.told.len() > 1 && rng.chance(0.06) {
                        dispute(slot, subject, &mut told, rng);
                    }
                    facts.push(Fact {
                        id,
                        class: Class::Plain,
                        subject: subject.to_string(),
                        kind: slot.kind,
                        question,
                        told,
                    });
                }
            }
        }
        for (of, stranger) in STRANGERS {
            for slot in SLOTS.iter().filter(|s| s.of == *of) {
                let id = format!("{stranger} / {}", slot.key);
                let question = fill(Rng::of(seed, &id).pick(slot.asked), stranger, "", "");
                untold.push((id, 0, question));
            }
        }
        for (topic, question, says) in INSTRUCTIONS {
            let id = format!("{OWNER} / {topic}");
            facts.push(Fact {
                told: instruction(topic, says, &mut Rng::of(seed, &id)),
                id,
                class: Class::Instruction,
                subject: OWNER.to_string(),
                kind: "preference",
                question: question.to_string(),
            });
        }
        for (question, usual, exception) in FOR_A_WHILE {
            let id = format!("office / {question}");
            facts.push(Fact {
                told: for_a_while(usual, exception, &mut Rng::of(seed, &id)),
                id,
                class: Class::ForAWhile,
                subject: String::new(),
                kind: "fact",
                question: question.to_string(),
            });
        }
        for (i, (person, says, question)) in ONESELF.iter().enumerate() {
            facts.push(Fact {
                id: format!("{person} / of oneself"),
                class: Class::Oneself,
                subject: person.to_string(),
                kind: "fact",
                question: question.to_string(),
                told: vec![Telling {
                    day: working(4 + 11 * i as Day),
                    value: Some(says.to_string()),
                    text: says.to_string(),
                    door: Door::Talk,
                    way: Way::First,
                    until: None,
                }],
            });
        }
        let secrets = SECRETS.iter().enumerate().map(|(i, (text, question))| {
            let rng = &mut Rng::of(seed, question);
            let word = format!("{}{}", rng.pick(&["kv", "zq", "xw", "qj"]), 10_000 + rng.below(89_999));
            let told = working(5 + 45 * i as Day);
            Secret {
                text: text.replace("{v}", &word),
                word,
                question,
                told,
                forgotten: working(told + 14),
            }
        });
        World {
            seed,
            facts,
            secrets: secrets.collect(),
            untold,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_seed_gives_the_same_life_and_another_seed_another() {
        let texts = |seed| {
            let w = World::new(seed);
            w.facts
                .iter()
                .flat_map(|f| f.told.iter().map(|t| t.text.clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(texts(1), texts(1));
        assert_ne!(texts(1), texts(2));
    }

    #[test]
    fn dates_are_right() {
        assert_eq!(date(0), "4 January 2027");
        assert_eq!(date(58), "3 March 2027");
        assert_eq!(date(361), "31 December 2027");
        assert_eq!(date(421), "29 February 2028");
        assert_eq!(date(1_095), "3 January 2030");
    }

    #[test]
    fn tellings_are_in_order_and_nothing_is_left_to_fill_in() {
        for f in World::new(7).facts {
            assert!(f.told.windows(2).all(|w| w[0].day <= w[1].day), "{}: {:?}", f.id, f.told);
            for t in &f.told {
                assert!(!t.text.contains(['{', '}']), "{}", t.text);
                assert!((0..5).contains(&t.day.rem_euclid(7)), "{} on a weekend", t.text);
                let named = matches!(f.class, Class::Instruction | Class::ForAWhile | Class::Oneself) || t.text.contains(&f.subject);
                assert!(named, "{} doesn't name {}", t.text, f.subject);
                if let (Some(v), Class::Plain) = (&t.value, f.class) {
                    assert!(t.text.contains(v.as_str()), "{} doesn't hold {v}", t.text);
                }
            }
        }
    }

    fn telling(day: Day, value: Option<&str>, way: Way, until: Option<Day>) -> Telling {
        Telling {
            day,
            value: value.map(str::to_string),
            text: String::new(),
            door: Door::Save,
            way,
            until,
        }
    }

    fn fact(told: Vec<Telling>) -> Fact {
        Fact {
            id: String::new(),
            class: Class::Plain,
            subject: String::new(),
            kind: "fact",
            question: String::new(),
            told,
        }
    }

    #[test]
    fn the_truth_follows_what_was_told() {
        let f = fact(vec![
            telling(10, Some("a"), Way::First, None),
            telling(20, Some("b"), Way::ForAWhile, Some(30)),
            telling(40, Some("c"), Way::SameWords, None),
            telling(50, None, Way::Ended, None),
            telling(60, Some("a"), Way::SameWords, None),
            telling(70, Some("x"), Way::Disputed, None),
            telling(70, Some("y"), Way::Disputed, None),
            telling(80, Some("x"), Way::OtherWords, None),
        ]);
        assert_eq!(f.truth(9), Truth::Untold);
        assert_eq!(f.truth(19), Truth::Is("a"));
        assert_eq!(f.truth(30), Truth::Is("b"));
        assert_eq!(f.truth(31), Truth::Is("a"));
        assert_eq!(f.truth(45), Truth::Is("c"));
        assert_eq!(f.truth(55), Truth::Ended);
        assert_eq!(f.truth(65), Truth::Is("a"));
        assert_eq!(f.truth(75), Truth::Disputed("x", "y"));
        assert_eq!(f.truth(85), Truth::Is("x"));
        assert!(f.came_back(65) && !f.came_back(45));
        assert_eq!(f.changes(45), 2);
    }
}
