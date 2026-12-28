use serde_json::{json, Value};

struct Logbook {
    desks: [&'static str; 4],
    items: [&'static str; 4],
    tasks: [&'static str; 4],
    book: &'static str,
}

const LOGBOOKS: [Logbook; 4] = [
    Logbook {
        desks: [
            "Broad Lane transfer desk",
            "Spoken Maps desk",
            "Maple Record Exchange",
            "Eastern Study Collection",
        ],
        items: ["pickup cartridges", "reel boxes", "catalog forms", "conservation sleeves"],
        tasks: [
            "preservation copy",
            "annotation check",
            "listening booth inventory",
            "sleeve replacement",
        ],
        book: "media supplies",
    },
    Logbook {
        desks: [
            "Lower Oven Store",
            "Fernbank Glaze Room",
            "Council Tile Store",
            "East Earthworks Bench",
        ],
        items: ["firing tiles", "sponge pads", "cone holders", "glaze jars"],
        tasks: ["firing test", "sample comparison", "glaze workshop", "surface inspection"],
        book: "kiln supplies",
    },
    Logbook {
        desks: ["Ashfield Relay", "West Fold Gate", "Bracken Recorder Hut", "Aldright Checkpoint"],
        items: ["wind socks", "acoustic pads", "tripod collars", "jumper leads"],
        tasks: ["hedge deployment", "overnight sweep", "microphone trial", "battery exchange"],
        book: "deployment supplies",
    },
    Logbook {
        desks: [
            "Clover Interchange",
            "Birch Avenue Dispatch",
            "Willow Crossing Office",
            "Northgate Inspector's Desk",
        ],
        items: ["route diagrams", "ramp spacers", "stop notices", "measuring wheels"],
        tasks: ["transfer trial", "entrance inspection", "rider review", "shelter repair"],
        book: "route supplies",
    },
];

const UNRELATED: Logbook = Logbook {
    desks: [
        "Mainsail Bookshop",
        "Quill Street Printer",
        "Watermill Reading Room",
        "Drybrook Periodicals",
    ],
    items: ["book plates", "ribbon bookmarks", "paper wrappers", "letterpress spacers"],
    tasks: ["reading circle", "subscription mailing", "book fair", "paper sample review"],
    book: "print supplies",
};

pub(super) fn record(slot: usize, seed: u64, index: usize) -> Value {
    // One in five records comes from the same domain as the principal scenario. Every
    // archive entry is independently addressable, and its payload survives an increase in size.
    let near = index.is_multiple_of(5);
    let n = (if near { index / 5 } else { index - index / 5 - 1 }) as u128 + u128::from(seed % 65_536);
    let logbook = if near { &LOGBOOKS[slot] } else { &UNRELATED };
    let desk = logbook.desks[(n % 4) as usize];
    let item = logbook.items[(n / 4 % 4) as usize];
    let task = logbook.tasks[(n / 16 % 4) as usize];
    let quantity = n / 64 % 31 + 2;
    let number = n / (64 * 31) + 1;
    let text = if near {
        format!(
            "On page {number} of the {} register, {desk} recorded {quantity} {item} set aside for the {task}.",
            logbook.book
        )
    } else {
        format!("{desk} entered {quantity} {item} on line {number} for this year's {task}.")
    };
    json!({"text": text, "about": [desk]})
}
