//! Authored scenario seeds and wording families. Values used as evidence markers do not appear in the questions.

pub struct Attribute {
    pub name: &'static str,
    pub subject: &'static str,
    pub other: &'static str,
    pub property: &'static str,
    pub paraphrase: &'static str,
    pub value: &'static str,
    pub wrong_value: &'static str,
    pub context: &'static str,
}

pub const ATTRIBUTES: &[Attribute] = &[
    Attribute {
        name: "conservation",
        subject: "Kestrel Mural",
        other: "Osprey Panel",
        property: "binder",
        paraphrase: "binding agent",
        value: "casein emulsion",
        wrong_value: "linseed resin",
        context: "The Kestrel Mural came from the disused tollhouse.",
    },
    Attribute {
        name: "printmaking",
        subject: "Maple Prospect",
        other: "Willow Outlook",
        property: "edition size",
        paraphrase: "number of prints",
        value: "seventy-four impressions",
        wrong_value: "forty-three proofs",
        context: "Maple Prospect was printed at the riverside workshop.",
    },
    Attribute {
        name: "horticulture",
        subject: "Grenadier Pear",
        other: "Pilgrim Pear",
        property: "rootstock",
        paraphrase: "grafting stock",
        value: "Quince Adams",
        wrong_value: "Pyrodwarf selection",
        context: "The Grenadier Pear came from a nursery near the lighthouse.",
    },
    Attribute {
        name: "acoustics",
        subject: "Hollow Bell",
        other: "Spiral Bell",
        property: "frequency",
        paraphrase: "fundamental pitch",
        value: "eight hundred twelve hertz",
        wrong_value: "six hundred thirty hertz",
        context: "The Hollow Bell was recorded in the tiled stairwell.",
    },
    Attribute {
        name: "astronomy",
        subject: "Pelican Survey",
        other: "Plover Survey",
        property: "exposure time",
        paraphrase: "shutter duration",
        value: "eighty-six seconds",
        wrong_value: "thirty-eight seconds",
        context: "The Pelican Survey used the western pier telescope.",
    },
    Attribute {
        name: "geometry",
        subject: "Mercer Viaduct",
        other: "Fleet Viaduct",
        property: "span length",
        paraphrase: "length of the main span",
        value: "ninety-two metres",
        wrong_value: "fifty-one metres",
        context: "The Mercer Viaduct crosses the canal beside the maltworks.",
    },
    Attribute {
        name: "bookbinding",
        subject: "Rowan Almanac",
        other: "Larch Gazette",
        property: "cover material",
        paraphrase: "material on the binding",
        value: "indigo buckram",
        wrong_value: "calfskin vellum",
        context: "The Rowan Almanac was catalogued in the winter folio series.",
    },
    Attribute {
        name: "geology",
        subject: "Dovetail Core",
        other: "Sundial Core",
        property: "porosity",
        paraphrase: "fraction of void space",
        value: "nineteen percent",
        wrong_value: "twenty-seven percent",
        context: "The Dovetail Core was taken north of the abandoned quarry.",
    },
    Attribute {
        name: "footwear",
        subject: "Rill Runner",
        other: "Firth Runner",
        property: "heel drop",
        paraphrase: "heel-to-toe offset",
        value: "eleven millimetres",
        wrong_value: "seven millimetres",
        context: "The Rill Runner uses a chevron tread for shale.",
    },
    Attribute {
        name: "lighting",
        subject: "Bracken Lamp",
        other: "Reed Lamp",
        property: "color temperature",
        paraphrase: "light temperature",
        value: "three thousand kelvin",
        wrong_value: "five thousand kelvin",
        context: "The Bracken Lamp takes its power from a wall dimmer.",
    },
    Attribute {
        name: "tailoring",
        subject: "Bramble Cape",
        other: "Sorrel Cape",
        property: "lining fabric",
        paraphrase: "material lining the cape",
        value: "copper habotai",
        wrong_value: "cream sateen",
        context: "The Bramble Cape has an embroidered collar clasp.",
    },
    Attribute {
        name: "radio",
        subject: "Tanager Beacon",
        other: "Pipit Beacon",
        property: "transmission power",
        paraphrase: "broadcast wattage",
        value: "twenty-four watts",
        wrong_value: "eighteen watts",
        context: "The Tanager Beacon signs on after the evening shipping forecast.",
    },
];

impl Attribute {
    pub fn questions(&self) -> [String; 8] {
        let Self {
            subject: s,
            property: p,
            paraphrase: a,
            ..
        } = self;
        [
            format!("What is the {p} of {s}?"),
            format!("Could you tell me what the {p} actually is for {s}?"),
            format!("What did they record as the {a} for {s}?"),
            format!("For {s}, what's listed under {p}?"),
            format!("Do the records give {s}'s {p}?"),
            format!("I need {s}'s exact {a}. What did they record?"),
            format!("Can we pin down the {p} they noted for {s}?"),
            format!("The {a} of {s} is what I'm trying to identify. Do we know it?"),
        ]
    }
}

pub struct Timeline {
    pub name: &'static str,
    pub subject: &'static str,
    pub other: &'static str,
    pub first_event: &'static str,
    pub last_event: &'static str,
    pub distracting_event: &'static str,
    pub dates: usize,
}

pub const TIMELINES: &[Timeline] = &[
    Timeline {
        name: "festival",
        subject: "Foxden Festival",
        other: "Winchford Fair",
        first_event: "lantern parade",
        last_event: "choir rehearsal",
        distracting_event: "ticket draw",
        dates: 0,
    },
    Timeline {
        name: "wetlands",
        subject: "Bittern Marsh",
        other: "Heron Pool",
        first_event: "culvert inspection",
        last_event: "reed planting",
        distracting_event: "staff picnic",
        dates: 1,
    },
    Timeline {
        name: "community",
        subject: "Leeward Arcade",
        other: "Upstream Arcade",
        first_event: "window replacement",
        last_event: "fire drill",
        distracting_event: "vendor orientation",
        dates: 2,
    },
    Timeline {
        name: "pretreatment",
        subject: "Cormorant Mill",
        other: "Sandpiper Mill",
        first_event: "flume cleaning",
        last_event: "pressure test",
        distracting_event: "crew handover",
        dates: 3,
    },
    Timeline {
        name: "aviation",
        subject: "Whitecap Glider",
        other: "Shoal Glider",
        first_event: "wing fitting",
        last_event: "tow launch",
        distracting_event: "hangar move",
        dates: 0,
    },
    Timeline {
        name: "archives",
        subject: "Juniper Archive",
        other: "Hawthorn Archive",
        first_event: "ledger scan",
        last_event: "exhibit opening",
        distracting_event: "badge renewal",
        dates: 1,
    },
    Timeline {
        name: "ceramics",
        subject: "Tern Kiln",
        other: "Gannet Kiln",
        first_event: "gas inspection",
        last_event: "glaze firing",
        distracting_event: "shelf restock",
        dates: 2,
    },
    Timeline {
        name: "restoration",
        subject: "Alder Organ",
        other: "Cypress Organ",
        first_event: "pipe cleaning",
        last_event: "tuning session",
        distracting_event: "choir visit",
        dates: 3,
    },
    Timeline {
        name: "robotics",
        subject: "Oriel Rover",
        other: "Atrium Rover",
        first_event: "battery swap",
        last_event: "slope trial",
        distracting_event: "firmware briefing",
        dates: 0,
    },
    Timeline {
        name: "waterway",
        subject: "Porlock Lock",
        other: "Ternmouth Lock",
        first_event: "gate lubrication",
        last_event: "barge passage",
        distracting_event: "fee review",
        dates: 1,
    },
    Timeline {
        name: "newsroom",
        subject: "Horizon Bulletin",
        other: "Headland Gazette",
        first_event: "layout review",
        last_event: "press run",
        distracting_event: "subscription call",
        dates: 2,
    },
    Timeline {
        name: "ecology",
        subject: "Pendle Common",
        other: "Acre Common",
        first_event: "soil survey",
        last_event: "pond sampling",
        distracting_event: "fence repair",
        dates: 3,
    },
];

pub struct Dates {
    pub first: &'static str,
    pub last: &'static str,
    pub outside: &'static str,
    pub as_of: &'static str,
    pub day: &'static str,
    pub days: u32,
}

pub const DATES: &[Dates] = &[
    Dates {
        first: "2024-02-28T15:00:00Z",
        last: "2024-03-01T04:30:00Z",
        outside: "2024-03-02T00:02:00Z",
        as_of: "2024-03-02T17:00:00Z",
        day: "2024-03-01",
        days: 2,
    },
    Dates {
        first: "2026-09-09T01:00:00Z",
        last: "2026-09-09T23:59:00Z",
        outside: "2026-09-10T00:03:00Z",
        as_of: "2026-09-10T12:00:00Z",
        day: "2026-09-09",
        days: 0,
    },
    Dates {
        first: "2026-01-21T21:40:00Z",
        last: "2026-01-22T00:00:00Z",
        outside: "2026-01-23T00:00:00Z",
        as_of: "2026-01-23T19:00:00Z",
        day: "2026-01-22",
        days: 1,
    },
    Dates {
        first: "2025-11-25T13:15:00Z",
        last: "2025-12-01T08:48:00Z",
        outside: "2025-12-02T07:00:00Z",
        as_of: "2025-12-02T11:00:00Z",
        day: "2025-12-01",
        days: 6,
    },
];

impl Timeline {
    pub fn window_questions(&self, day: &str) -> [String; 8] {
        let Self {
            subject: s, last_event: b, ..
        } = self;
        [
            format!("Did {s} have its {b} yesterday?"),
            format!("What happened with the {b} at {s} yesterday?"),
            format!("On {day}, was there a {b} at {s}?"),
            format!("Can you find yesterday's {b} at {s}?"),
            format!("Looking back at yesterday only, do we have a record of {s}'s {b}?"),
            format!("Was the {b} at {s} held the day before today?"),
            format!("I'd like the {b} entry for {s} dated {day}. Is there one?"),
            format!("What is the record of {s}'s {b} from yesterday?"),
        ]
    }

    pub fn interval_questions(&self) -> [String; 8] {
        let Self {
            subject: s,
            first_event: a,
            last_event: b,
            ..
        } = self;
        [
            format!("How many calendar days separated the {a} and the {b} at {s}?"),
            format!("At {s}, what was the gap in days between the {b} and the {a}?"),
            format!("What was the span in calendar days from {s}'s {a} to its {b}?"),
            format!("How many days apart were {s}'s {a} and {b}?"),
            format!("At {s} there was a {a} and a {b}. How many days lay between those dates?"),
            format!("How many days after the {a} was the {b} at {s}?"),
            format!("Between the {b} and the {a}, how many calendar days elapsed at {s}?"),
            format!("Give the interval in days between {s}'s {a} and {b}."),
        ]
    }

    pub fn order_questions(&self) -> [String; 8] {
        let Self {
            subject: s,
            first_event: a,
            last_event: b,
            ..
        } = self;
        [
            format!("At {s}, which came first, the {b} or the {a}?"),
            format!("Did the {a} at {s} happen before the {b}?"),
            format!("Put the {b} and the {a} at {s} in chronological order."),
            format!("Which was earlier at {s}, the {a} or the {b}?"),
            format!("I have the {b} and the {a} in my notes for {s}. In what order did they occur?"),
            format!("What happened first at {s}, the {b} or the {a}?"),
            format!("Can you order {s}'s {a} and {b} from earliest to latest?"),
            format!("Between {s}'s {b} and {a}, which was the earlier event?"),
        ]
    }
}

#[derive(Clone, Copy)]
pub enum Predicate {
    Residence,
    Employer,
    Occupation,
}

impl Predicate {
    pub fn name(self) -> &'static str {
        match self {
            Self::Residence => "LIVES_IN",
            Self::Employer => "WORKS_AT",
            Self::Occupation => "WORKS_AS",
        }
    }

    pub fn evidence(self, subject: &str, value: &str) -> String {
        match self {
            Self::Residence => format!("{subject} keeps a permanent address in {value}."),
            Self::Employer => format!("{subject} is on the payroll of {value}."),
            Self::Occupation => format!("{subject} earns a living as a {value}."),
        }
    }

    pub fn questions(self, s: &str) -> [String; 8] {
        match self {
            Self::Residence => [
                format!("Where does {s} live?"),
                format!("Which town is {s}'s home?"),
                format!("Can you tell me where {s} resides?"),
                format!("Where is {s}'s residence?"),
                format!("What place does {s} call home?"),
                format!("For {s}, what is the recorded place of residence?"),
                format!("In which town does {s} live?"),
                format!("What's the place where {s} makes a home?"),
            ],
            Self::Employer => [
                format!("Who does {s} work for?"),
                format!("Where does {s} work?"),
                format!("Which organization employs {s}?"),
                format!("Can you identify {s}'s employer?"),
                format!("What company is {s} employed by?"),
                format!("Which workplace is on record for {s}?"),
                format!("Who is listed as the employer of {s}?"),
                format!("Which organization does {s} work at?"),
            ],
            Self::Occupation => [
                format!("What does {s} do for work?"),
                format!("What is {s}'s job title?"),
                format!("What role does {s} work in?"),
                format!("Which occupation is recorded for {s}?"),
                format!("What does {s} work as?"),
                format!("What kind of job does {s} have?"),
                format!("Can you give me {s}'s professional role?"),
                format!("What is the job listed for {s}?"),
            ],
        }
    }
}

pub struct State {
    pub subject: &'static str,
    pub other: &'static str,
    pub predicate: Predicate,
    pub original: &'static str,
    pub correction: &'static str,
    pub distraction: &'static str,
}

use Predicate::{Employer, Occupation, Residence};

pub const STATES: &[State] = &[
    State {
        subject: "Dina Halloran",
        other: "Rory Halloran",
        predicate: Residence,
        original: "Cape Venn",
        correction: "East Lydd",
        distraction: "Mere Down",
    },
    State {
        subject: "Kenji Oura",
        other: "Akira Oura",
        predicate: Employer,
        original: "Siskin Marine",
        correction: "Prism Cartography",
        distraction: "Jacamar Logistics",
    },
    State {
        subject: "Emil Kovac",
        other: "Toma Kovac",
        predicate: Occupation,
        original: "range ecologist",
        correction: "river surveyor",
        distraction: "park warden",
    },
    State {
        subject: "Sofia Terzi",
        other: "Marta Terzi",
        predicate: Residence,
        original: "Beck Underwood",
        correction: "Furn Fell",
        distraction: "Nith Howe",
    },
    State {
        subject: "Jasper Vale",
        other: "Gideon Vale",
        predicate: Employer,
        original: "Samphire Books",
        correction: "Wasp Editions",
        distraction: "Waxwing Press",
    },
    State {
        subject: "Rhona Dent",
        other: "Milo Dent",
        predicate: Occupation,
        original: "watch repairer",
        correction: "clock restorer",
        distraction: "lathe operator",
    },
    State {
        subject: "Noemi Halasz",
        other: "Judit Halasz",
        predicate: Residence,
        original: "Rush Wick",
        correction: "Berrin Moss",
        distraction: "Skern Ness",
    },
    State {
        subject: "Amina Juma",
        other: "Zena Juma",
        predicate: Employer,
        original: "Anchor Ceramics",
        correction: "Pumice Studio",
        distraction: "Meadow Casting",
    },
    State {
        subject: "Mateo Rivas",
        other: "Luis Rivas",
        predicate: Occupation,
        original: "score engraver",
        correction: "harp technician",
        distraction: "choral arranger",
    },
    State {
        subject: "Nils Ekdal",
        other: "Viggo Ekdal",
        predicate: Residence,
        original: "Yew Ford",
        correction: "Bleat Cross",
        distraction: "Dunn Holt",
    },
    State {
        subject: "Anouk Visser",
        other: "Pieter Visser",
        predicate: Employer,
        original: "Capstan Electrical",
        correction: "Dormer Lighting",
        distraction: "Kingfisher Controls",
    },
    State {
        subject: "Rowena Shay",
        other: "Clara Shay",
        predicate: Occupation,
        original: "pattern drafter",
        correction: "textile conservator",
        distraction: "costume fitter",
    },
];
