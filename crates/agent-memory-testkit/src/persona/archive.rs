//! Deterministic background load with domain-specific and unrelated records.
use super::types::Split;
use serde_json::{json, Value};

/// SplitMix64's finalizer distributes the seed bits without platform-dependent hashing.
pub(super) fn mix(mut value: u64) -> u64 {
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    value ^ (value >> 31)
}

pub(super) fn background(split: Split, seed_hash: u64, persona: usize, i: usize) -> Value {
    // Every fifth entry is domain-adjacent. Each family enumerates independent dimensions of
    // a logbook entry; after a full cycle it advances the actual crate, tray or cart number.
    let near = i.is_multiple_of(5);
    let origin = if near { i / 5 } else { i - i / 5 - 1 };
    let n = origin as u128 + u128::from((seed_hash ^ mix(persona as u64)) % 65_536);
    let section = (n % 8) as usize;
    let supply = (n / 8 % 8) as usize;
    let purpose = (n / 64 % 8) as usize;
    let quantity = n / 512 % 24 + 2;
    let item_number = n / (512 * 24) + 1;
    let (sections, supplies, reasons): ([_; 8], [_; 8], [_; 8]) = match (split, near) {
        (Split::Fit, true) => (
            [
                "North Quay Clinic",
                "Shell Bank Station",
                "Sedgewick Rescue",
                "Floodgate Annex",
                "Gull Rock Center",
                "West Pier Station",
                "Willow Bay Clinic",
                "Plover House",
            ],
            [
                "mooring lines",
                "folding saws",
                "handheld radios",
                "rubber boots",
                "float vests",
                "clip lights",
                "dry bags",
                "signal flags",
            ],
            [
                "low-tide practice",
                "an afternoon jetty survey",
                "the wader fitting",
                "a dock safety walk",
                "the skiff inspection",
                "radio certification practice",
                "rope handling drills",
                "the tide gauge check",
            ],
        ),
        (Split::Fit, false) => (
            [
                "Bramble Bindery",
                "Saltby Library",
                "Amber Lane Archive",
                "Hollywell Print Shop",
                "Fennec Books",
                "Camber Paper Mill",
                "Brackish Press",
                "Tern Street Studio",
            ],
            [
                "linen book tapes",
                "cloth covers",
                "bone folders",
                "paperweights",
                "letter trays",
                "paper guides",
                "inking rollers",
                "cardboard spacers",
            ],
            [
                "repairing atlases",
                "binding journals",
                "setting broadsides",
                "mounting maps",
                "storing broadsheets",
                "printing broadsides",
                "making book jackets",
                "creasing pamphlets",
            ],
        ),
        (Split::Confirm, true) => (
            [
                "Lumina Playhouse",
                "Ivory Curtain Theater",
                "Juniper Rep",
                "Valley Opera",
                "Trestle Stage",
                "Hexagon Arts Hall",
                "Spindle Theater",
                "Old Orchard Hall",
            ],
            [
                "counterweights",
                "paint sample rings",
                "safety rail brackets",
                "cloth drops",
                "clamp lamps",
                "dimmer sliders",
                "deck brushes",
                "cue folders",
            ],
            [
                "the scaffold training",
                "balcony inspections",
                "the stage paint trial",
                "a proscenium repair",
                "the dress rehearsal",
                "a lighting induction",
                "a blocking run",
                "an audience drill",
            ],
        ),
        (Split::Confirm, false) => (
            [
                "Stein Plaza Works",
                "Mosaic Cycling Hub",
                "Montane Cycle Club",
                "Elm Wheel House",
                "Marten Workshop",
                "Wicket Station",
                "Cove Bike Library",
                "Hayloft Hire",
            ],
            [
                "pedal reflectors",
                "chain guides",
                "saddle covers",
                "valve caps",
                "tire levers",
                "front mudguards",
                "bar ends",
                "spoke keys",
            ],
            [
                "Saturday's ride",
                "a wheel building class",
                "the brake service",
                "an after-school session",
                "a rainy weather check",
                "the bike loan program",
                "the mountain route",
                "a frame repair",
            ],
        ),
        (Split::Heldout, true) => (
            [
                "Granada Food Hub",
                "Fig Leaf Market",
                "Tamarind Grocers",
                "Huerta Community Store",
                "Morning Basket",
                "Quince Kitchen",
                "Zinnia Food Hall",
                "Vista Street Cooperative",
            ],
            [
                "flour scoops",
                "glass jam jars",
                "scale pans",
                "basket liners",
                "chalkboard clips",
                "potato sacks",
                "freezer labels",
                "apple dividers",
            ],
            [
                "the orchard delivery",
                "that week's stocktake",
                "a jam demonstration",
                "the flour invoice check",
                "the bulk-bin restock",
                "an alarm test",
                "stall orientation",
                "a produce order",
            ],
        ),
        (Split::Heldout, false) => (
            [
                "Caldera Tileworks",
                "Blue Kiln Guild",
                "Prado Ceramics",
                "Río Clay Club",
                "Marlin Pottery",
                "Cobalt Workshop",
                "Sierra Studio",
                "Olive Yard Guild",
            ],
            [
                "wire cutters",
                "slab guides",
                "wooden ribs",
                "sponge holders",
                "glaze brushes",
                "apron ties",
                "clay stamps",
                "turntable mats",
            ],
            [
                "a porcelain class",
                "an outdoor firing",
                "a wheel demonstration",
                "making sample bowls",
                "the weekend workshop",
                "the tile fitting",
                "that evening's glazing",
                "a handle repair",
            ],
        ),
        (Split::Audit, _) => unreachable!("the audit has its own archive"),
    };
    let site = sections[section];
    let object = supplies[supply];
    let reason = reasons[purpose];
    let text = match (split, near) {
        (Split::Fit, true) => format!("At {site}, locker {item_number} holds a set of {quantity} {object} reserved for {reason}."),
        (Split::Fit, false) => format!("{site} pulled a set of {quantity} {object} from flat drawer {item_number} for {reason}."),
        (Split::Confirm, true) => {
            format!("For {reason}, put the {quantity} {object} on cart {item_number} back in the {site} service corridor.")
        }
        (Split::Confirm, false) => format!("The inventory at {site} assigns {quantity} {object} in bin {item_number} to {reason}."),
        (Split::Heldout, true) => format!("Before {reason}, {site} set crate {item_number} of {quantity} {object} by the packing bench."),
        (Split::Heldout, false) => {
            format!("The morning crew at {site} checked out {quantity} {object} from tray {item_number} ahead of {reason}.")
        }
        (Split::Audit, _) => unreachable!("the audit has its own archive"),
    };
    json!({"text": text, "about": [site]})
}
