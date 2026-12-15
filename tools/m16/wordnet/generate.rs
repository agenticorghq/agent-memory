use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::Path;

#[path = "../../../crates/agent-memory-core/src/read/recall/decision/lexicon/format.rs"]
mod format;

use format::{MAX_BYTES, MAX_WORDS, NOUN_ENDINGS};

const MAX_HYPERNYM_HOPS: usize = 5;
const MIN_CLASS_DEPTH: usize = 4;
const BYTE_BUDGET: usize = 250 * 1024;

type Synset = u32;
type Synsets = BTreeSet<Synset>;
type Hierarchy = BTreeMap<Synset, Synsets>;

#[derive(Default)]
struct Entry {
    classes: Synsets,
    ancestors: Synsets,
}

fn surface(lemma: &str) -> Option<String> {
    let phrase = lemma.replace('_', " ");
    let mut words = phrase.split(' ');
    if phrase.len() > MAX_BYTES
        || !words
            .clone()
            .all(|word| !word.is_empty() && word.bytes().all(|byte| byte.is_ascii_lowercase()))
        || words.by_ref().count() > MAX_WORDS
    {
        return None;
    }
    Some(phrase)
}

fn direct_parents(data_path: &Path) -> Hierarchy {
    fs::read_to_string(data_path)
        .expect("read data.noun")
        .lines()
        .filter(|line| !line.starts_with(' '))
        .map(|line| {
            let fields: Vec<_> = line.split('|').next().unwrap().split_whitespace().collect();
            let word_count = usize::from_str_radix(fields[3], 16).unwrap();
            let parents = fields[5 + 2 * word_count..]
                .chunks_exact(4)
                .filter(|edge| edge[0] == "@" && edge[2] == "n" && edge[3] == "0000")
                .map(|edge| edge[1].parse().unwrap())
                .collect();
            (fields[0].parse().unwrap(), parents)
        })
        .collect()
}

fn bounded_ancestors(parents: &Hierarchy, synset: Synset) -> Synsets {
    let mut seen = Synsets::new();
    let mut frontier = Synsets::from([synset]);
    for _ in 0..MAX_HYPERNYM_HOPS {
        frontier = frontier
            .iter()
            .flat_map(|node| &parents[node])
            .copied()
            .filter(|node| seen.insert(*node))
            .collect();
        if frontier.is_empty() {
            break;
        }
    }
    seen
}

fn narrow_class(parents: &Hierarchy, synset: Synset, hops: usize) -> bool {
    hops == 0 || (!parents[&synset].is_empty() && parents[&synset].iter().all(|parent| narrow_class(parents, *parent, hops - 1)))
}

fn significant_senses(senses: &[(Synset, usize)]) -> Synsets {
    let total: usize = senses.iter().map(|(_, tags)| tags).sum();
    if let Some(&(synset, _)) = senses.iter().find(|(_, tags)| *tags >= 5 && 5 * tags >= 4 * total) {
        return Synsets::from([synset]);
    }
    senses.iter().filter(|(_, tags)| *tags > 0).map(|(synset, _)| *synset).collect()
}

fn write_ids(file: &mut Vec<u8>, ids: &Synsets, class_ids: &BTreeMap<Synset, u16>) {
    file.extend(ids.iter().flat_map(|synset| class_ids[synset].to_le_bytes()));
}

// Learn which classes a modifier can qualify from independent dictionary
// compounds. Require three different heads and two different meanings. Never
// infer a head for a known compound whose dictionary meaning disagrees.
fn modifiers(
    nouns: &BTreeMap<String, Vec<(Synset, usize)>>,
    domains: &BTreeMap<Synset, u8>,
    parents: &Hierarchy,
    classes: &Synsets,
    entries: &mut BTreeMap<String, Entry>,
) {
    let mut examples = BTreeMap::<(&str, Synset), (BTreeSet<&str>, Synsets)>::new();
    for (phrase, senses) in nouns {
        let Some((modifier, head)) = phrase.split_once(' ') else { continue };
        let Some(uses) = nouns.get(modifier) else { continue };
        if head.contains(' ')
            || !senses
                .iter()
                .all(|(id, _)| uses.iter().any(|(sense, _)| domains[sense] == domains[id]))
        {
            continue;
        }
        let mut common = bounded_ancestors(parents, senses[0].0);
        common.retain(|class| classes.contains(class));
        for (id, _) in &senses[1..] {
            let path = bounded_ancestors(parents, *id);
            common.retain(|class| path.contains(class));
        }
        for class in common {
            let (heads, meanings) = examples.entry((modifier, class)).or_default();
            heads.insert(head);
            meanings.extend(senses.iter().map(|(id, _)| id));
        }
    }
    for ((word, class), (heads, meanings)) in examples {
        if heads.len() >= 3 && meanings.len() >= 2 {
            entries.entry(format!("#{word}")).or_default().ancestors.insert(class);
        }
    }
    for phrase in nouns.keys() {
        let Some((modifier, head)) = phrase.split_once(' ') else { continue };
        if let (Some(left), Some(right)) = (entries.get(&format!("#{modifier}")), entries.get(head)) {
            if !left.ancestors.is_disjoint(&right.ancestors) {
                entries.entry(phrase.clone()).or_default();
            }
        }
    }
}

fn main() {
    let [dict, license, output]: [String; 3] = env::args()
        .skip(1)
        .collect::<Vec<_>>()
        .try_into()
        .expect("usage: generate DICT_DIR LICENSE OUTPUT");
    let dict = Path::new(&dict);
    let parents = direct_parents(&dict.join("data.noun"));
    let mut nouns = BTreeMap::<String, Vec<(Synset, usize)>>::new();
    let mut domains = BTreeMap::new();
    let index = fs::read_to_string(dict.join("index.sense")).expect("read index.sense");
    for line in index.lines() {
        let fields: Vec<_> = line.split_whitespace().collect();
        let (lemma, sense_key) = fields[0].split_once('%').unwrap();
        if sense_key.starts_with("1:") {
            if let Some(noun) = surface(lemma) {
                domains.insert(fields[1].parse().unwrap(), sense_key[2..4].parse().unwrap());
                nouns
                    .entry(noun)
                    .or_default()
                    .push((fields[1].parse().unwrap(), fields[3].parse().unwrap()));
            }
        }
    }

    let single_words = nouns.iter().filter(|(word, _)| !word.contains(' '));
    let mut eligible_classes = Synsets::new();
    let mut head_senses = BTreeMap::new();
    let mut class_senses = BTreeMap::new();
    for (word, senses) in single_words.clone() {
        let tagged = significant_senses(senses);
        if tagged.is_empty() {
            continue;
        }
        head_senses.insert(word.as_str(), tagged);
        let classes: Synsets = senses
            .iter()
            .filter(|(id, count)| *count > 0 && narrow_class(&parents, *id, MIN_CLASS_DEPTH))
            .map(|(id, _)| *id)
            .collect();
        eligible_classes.extend(&classes);
        class_senses.insert(word.as_str(), classes);
    }

    let mut entries = BTreeMap::<String, Entry>::new();
    let mut used_classes = Synsets::new();
    for (word, senses) in &head_senses {
        let mut paths = senses.iter().map(|sense| bounded_ancestors(&parents, *sense));
        let mut ancestors = paths.next().unwrap();
        ancestors.retain(|id| eligible_classes.contains(id));
        for path in paths {
            ancestors.retain(|id| path.contains(id));
        }
        used_classes.extend(&ancestors);
        entries.insert(
            (*word).to_owned(),
            Entry {
                classes: Synsets::new(),
                ancestors,
            },
        );
    }
    for (word, classes) in class_senses {
        entries.get_mut(word).unwrap().classes = classes.intersection(&used_classes).copied().collect();
    }

    // A recognized compound can license head selection if each dictionary sense
    // of the compound is a synonym or hyponym of an eligible head sense.
    for (phrase, senses) in &nouns {
        if !senses.iter().any(|(_, tags)| *tags > 0) {
            continue;
        }
        let Some((_, head_word)) = phrase.rsplit_once(' ') else {
            continue;
        };
        let Some(head) = entries.get(head_word).filter(|entry| !entry.ancestors.is_empty()) else {
            continue;
        };
        let head_ids = &head_senses[head_word];
        let transparent = senses
            .iter()
            .all(|(synset, _)| head_ids.contains(synset) || !head_ids.is_disjoint(&bounded_ancestors(&parents, *synset)));
        if transparent {
            entries.insert(
                phrase.clone(),
                Entry {
                    classes: Synsets::new(),
                    ancestors: head.ancestors.clone(),
                },
            );
        }
    }

    // Block a suffix rewrite when the spelling is a WordNet lemma or another
    // possible base exists, including lemmas with no tagged senses.
    let mut inflections = BTreeMap::<String, BTreeSet<&str>>::new();
    for word in nouns.keys() {
        for (plural, singular) in NOUN_ENDINGS {
            if let Some(stem) = word.strip_suffix(singular) {
                inflections.entry(format!("{stem}{plural}")).or_default().insert(word);
            }
        }
    }
    for (word, bases) in inflections {
        if (bases.len() > 1 || nouns.contains_key(&word)) && bases.iter().any(|base| entries.contains_key(*base)) {
            entries.entry(word).or_default();
        }
    }
    let exceptions = fs::read_to_string(dict.join("noun.exc")).expect("read noun.exc");
    let mut irregular = BTreeMap::<String, BTreeSet<String>>::new();
    for line in exceptions.lines() {
        let mut forms = line.split_whitespace();
        let Some(plural) = forms.next().and_then(surface) else {
            continue;
        };
        irregular.entry(plural).or_default().extend(forms.filter_map(surface));
    }
    for (plural, bases) in irregular {
        if nouns.contains_key(&plural) {
            entries.entry(plural).or_default();
        } else if bases.len() == 1 {
            let base = bases.first().unwrap();
            if let Some(entry) = entries.get(base) {
                let alias = Entry {
                    classes: entry.classes.clone(),
                    ancestors: entry.ancestors.clone(),
                };
                entries.insert(plural, alias);
            } else {
                entries.entry(plural).or_default();
            }
        } else {
            entries.entry(plural).or_default();
        }
    }

    modifiers(&nouns, &domains, &parents, &used_classes, &mut entries);
    let class_ids: BTreeMap<_, _> = used_classes
        .into_iter()
        .enumerate()
        .map(|(index, id)| (id, u16::try_from(index).expect("too many class IDs")))
        .collect();
    let mut file = Vec::new();
    let mut offset = u32::try_from((entries.len() + 2) * 4).unwrap();
    file.extend(u32::try_from(entries.len()).unwrap().to_le_bytes());
    for (word, entry) in &entries {
        file.extend(offset.to_le_bytes());
        offset += u32::try_from(word.len() + 2 + 2 * (entry.classes.len() + entry.ancestors.len())).unwrap();
    }
    file.extend(offset.to_le_bytes());
    for (word, entry) in &entries {
        file.extend(word.as_bytes());
        file.push(0);
        file.push(u8::try_from(entry.classes.len()).expect("too many classes for one word"));
        write_ids(&mut file, &entry.classes, &class_ids);
        write_ids(&mut file, &entry.ancestors, &class_ids);
    }
    assert_eq!(file.len(), offset as usize);
    file.extend(fs::read(license).expect("read WordNet license"));
    assert!(file.len() <= BYTE_BUDGET, "WordNet table uses {} bytes", file.len());
    fs::write(output, &file).expect("write lexical table");
    eprintln!(
        "{} bytes including the license, {} entries, {} class IDs",
        file.len(),
        entries.len(),
        class_ids.len()
    );
}
