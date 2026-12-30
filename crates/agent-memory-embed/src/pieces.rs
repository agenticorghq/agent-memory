//! A Unigram vocabulary (SentencePiece, as the multilingual verifier has) in a twentieth of the library's memory.
//!
//! `tokenizers` keeps the 250,000 pieces as a tree with a hash map in every node, 230 MiB of heap for a 17 MB file.
//! Here the tree is three flat arrays, 9 bytes a node: the nodes stand level by level, so the children of a node are
//! next to each other and those of the next node follow. The library still does all the rest (normalizing, splitting,
//! special tokens, truncation), and the tokens are the same, which the tests below check against its own model.

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};

use agent_memory_core::ports::EmbedError;
use serde::de::{Error, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};
use tokenizers::models::unigram::UnigramTrainer;
use tokenizers::{EncodeInput, Encoding, Model, Result, Token, Tokenizer, TruncationParams};

use crate::word_emb::err;
use crate::{read_tokenizer, With};

/// No piece ends at this node.
const NONE: u32 = u32::MAX;
/// How much less likely than the rarest piece an unknown character is (SentencePiece's own number).
const UNKNOWN_PENALTY: f64 = 10.0;

/// The pieces with their scores, and the tree that finds those a text starts with.
pub(crate) struct Pieces {
    /// All pieces one after the other, and where each ends.
    text: Box<str>,
    ends: Box<[u32]>,
    scores: Box<[f64]>,
    unknown: Option<u32>,
    unknown_score: f64,
    /// The children of node `n` are the nodes `first[n]..first[n + 1]`, in the order of their bytes.
    first: Box<[u32]>,
    /// The byte that leads to each node, and the piece that ends there.
    byte: Box<[u8]>,
    piece: Box<[u32]>,
}

impl Pieces {
    fn new(text: String, ends: Vec<u32>, scores: Vec<f64>, unknown: Option<u32>) -> Result<Pieces> {
        if unknown.is_some_and(|id| id as usize >= ends.len()) {
            return Err("the unknown piece is not in the vocabulary".into());
        }
        let lowest = scores.iter().copied().fold(f64::INFINITY, f64::min);
        let mut pieces = Pieces {
            text: text.into(),
            ends: ends.into(),
            scores: scores.into(),
            unknown,
            unknown_score: lowest - UNKNOWN_PENALTY,
            first: Box::default(),
            byte: Box::default(),
            piece: Box::default(),
        };
        pieces.grow();
        Ok(pieces)
    }

    fn get(&self, id: u32) -> &str {
        let id = id as usize;
        let start = id.checked_sub(1).map_or(0, |before| self.ends[before] as usize);
        &self.text[start..self.ends[id] as usize]
    }

    /// Makes the tree, one level after the other. A node is a run of the sorted pieces that start alike.
    fn grow(&mut self) {
        let mut sorted: Vec<u32> = (0..self.ends.len() as u32).collect();
        // Of two equal pieces the later one counts, as in the library.
        sorted.sort_unstable_by(|&a, &b| self.get(a).cmp(self.get(b)).then(a.cmp(&b)));
        let (mut first, mut byte, mut piece) = (Vec::new(), vec![0], Vec::new());
        let mut level = vec![(0, sorted.len())];
        let mut depth = 0;
        while !level.is_empty() {
            let mut next = Vec::new();
            for (mut from, to) in level {
                first.push(byte.len() as u32);
                let mut ends_here = NONE;
                while from < to && self.get(sorted[from]).len() == depth {
                    ends_here = sorted[from];
                    from += 1;
                }
                piece.push(ends_here);
                while from < to {
                    let label = self.get(sorted[from]).as_bytes()[depth];
                    let run = sorted[from..to].partition_point(|&id| self.get(id).as_bytes()[depth] == label);
                    byte.push(label);
                    next.push((from, from + run));
                    from += run;
                }
            }
            level = next;
            depth += 1;
        }
        first.push(byte.len() as u32);
        (self.first, self.byte, self.piece) = (first.into(), byte.into(), piece.into());
    }

    /// The node that `label` leads to from `node`.
    fn child(&self, node: usize, label: u8) -> Option<usize> {
        let (from, to) = (self.first[node] as usize, self.first[node + 1] as usize);
        self.byte[from..to].binary_search(&label).ok().map(|at| from + at)
    }

    /// The pieces that `text` starts with, the shortest first, each with its length.
    fn starting<'a>(&'a self, text: &'a [u8]) -> impl Iterator<Item = (usize, u32)> + 'a {
        let mut node = 0;
        let nodes = text.iter().map_while(move |&label| {
            node = self.child(node, label)?;
            Some(node)
        });
        nodes
            .enumerate()
            .filter_map(|(at, node)| Some((at + 1, self.piece[node])).filter(|&(_, id)| id != NONE))
    }

    fn find(&self, piece: &str) -> Option<u32> {
        let node = piece.bytes().try_fold(0, |node, label| self.child(node, label))?;
        Some(self.piece[node]).filter(|&id| id != NONE)
    }

    /// The most likely way to cut `text` into pieces (Viterbi), each as its end and its piece. Unknown characters next
    /// to each other are one.
    fn cut(&self, text: &str) -> Result<Vec<(usize, u32)>> {
        /// The best way to a position: its score, and where its last piece starts.
        #[derive(Clone, Copy)]
        struct Best(f64, usize, u32);
        let mut best: Vec<Option<Best>> = vec![None; text.len() + 1];
        for (start, c) in text.char_indices() {
            let so_far = best[start].map_or(0.0, |b| b.0);
            let mut reach = |end: usize, score: f64, id: Option<u32>| -> Result<()> {
                let score = score + so_far;
                if best[end].is_none_or(|b| score > b.0) {
                    let id = id.ok_or("an unknown character, and the vocabulary has no piece for it")?;
                    best[end] = Some(Best(score, start, id));
                }
                Ok(())
            };
            let mut alone = false;
            for (len, id) in self.starting(&text.as_bytes()[start..]) {
                reach(start + len, self.scores[id as usize], Some(id))?;
                alone |= len == c.len_utf8();
            }
            if !alone {
                reach(start + c.len_utf8(), self.unknown_score, self.unknown)?;
            }
        }
        let mut cuts: Vec<(usize, u32)> = Vec::new();
        let mut end = text.len();
        while end > 0 {
            let Best(_, start, id) = best[end].ok_or("a position that no piece reaches")?;
            let same = Some(id) == self.unknown && cuts.last().is_some_and(|last| last.1 == id);
            if !same {
                cuts.push((end, id));
            }
            end = start;
        }
        cuts.reverse();
        Ok(cuts)
    }
}

impl Model for Pieces {
    type Trainer = UnigramTrainer;

    fn tokenize(&self, text: &str) -> Result<Vec<Token>> {
        let mut start = 0;
        let tokens = self.cut(text)?.into_iter().map(|(end, id)| {
            let from = std::mem::replace(&mut start, end);
            let piece = &text[from..end];
            // Unknown characters can make up a piece together, which then counts.
            let id = if Some(id) == self.unknown {
                self.find(piece).unwrap_or(id)
            } else {
                id
            };
            Token::new(id, piece.to_string(), (from, end))
        });
        Ok(tokens.collect())
    }

    fn token_to_id(&self, token: &str) -> Option<u32> {
        self.find(token)
    }

    fn id_to_token(&self, id: u32) -> Option<String> {
        ((id as usize) < self.ends.len()).then(|| self.get(id).to_string())
    }

    fn get_vocab(&self) -> HashMap<String, u32> {
        (0..self.ends.len() as u32).map(|id| (self.get(id).to_string(), id)).collect()
    }

    fn get_vocab_size(&self) -> usize {
        self.ends.len()
    }

    fn save(&self, _: &Path, _: Option<&str>) -> Result<Vec<PathBuf>> {
        Err("this vocabulary is only for reading".into())
    }

    fn get_trainer(&self) -> UnigramTrainer {
        UnigramTrainer::default()
    }
}

/// The `model` of a `tokenizer.json`. Anything but a plain Unigram vocabulary is an error, and then the library's own
/// model reads it.
impl<'de> Deserialize<'de> for Pieces {
    fn deserialize<D: Deserializer<'de>>(from: D) -> std::result::Result<Pieces, D::Error> {
        struct Whole;
        impl<'de> Visitor<'de> for Whole {
            type Value = Pieces;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a Unigram vocabulary")
            }

            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> std::result::Result<Pieces, M::Error> {
                let (mut kind, mut unknown, mut vocabulary) = (None, None, None);
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "type" => kind = Some(map.next_value::<String>()?),
                        "unk_id" => unknown = map.next_value()?,
                        "vocab" if vocabulary.is_none() => vocabulary = Some(map.next_value()?),
                        "vocab" => return Err(M::Error::duplicate_field("vocab")),
                        "byte_fallback" => {
                            if map.next_value()? {
                                return Err(M::Error::custom("single bytes as pieces"));
                            }
                        }
                        _ => drop(map.next_value::<IgnoredAny>()?),
                    }
                }
                if kind.as_deref() != Some("Unigram") {
                    return Err(M::Error::custom("no Unigram vocabulary"));
                }
                let Vocabulary { text, ends, scores } = vocabulary.ok_or_else(|| M::Error::missing_field("vocab"))?;
                Pieces::new(text, ends, scores, unknown).map_err(M::Error::custom)
            }
        }
        from.deserialize_map(Whole)
    }
}

/// `[["piece", score], …]`, read piece by piece into one text.
#[derive(Default)]
struct Vocabulary {
    text: String,
    ends: Vec<u32>,
    scores: Vec<f64>,
}

impl<'de> Deserialize<'de> for Vocabulary {
    fn deserialize<D: Deserializer<'de>>(from: D) -> std::result::Result<Vocabulary, D::Error> {
        from.deserialize_seq(Vocabulary::default())
    }
}

impl<'de> Visitor<'de> for Vocabulary {
    type Value = Vocabulary;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("pieces with their scores")
    }

    fn visit_seq<S: SeqAccess<'de>>(mut self, mut seq: S) -> std::result::Result<Vocabulary, S::Error> {
        while let Some((piece, score)) = seq.next_element::<(String, f64)>()? {
            self.text.push_str(&piece);
            self.ends.push(u32::try_from(self.text.len()).map_err(S::Error::custom)?);
            self.scores.push(score);
        }
        Ok(self)
    }
}

/// A verifier's tokenizer: with [`Pieces`] where the vocabulary is one, otherwise the library's.
pub(crate) enum PairTokenizer {
    Pieces(Box<With<Pieces>>),
    Library(Box<Tokenizer>),
}

impl PairTokenizer {
    /// Reads `tokenizer.json`, without padding.
    pub(crate) fn load(dir: &Path, truncation: TruncationParams) -> std::result::Result<Self, EmbedError> {
        let text = std::fs::read_to_string(dir.join("tokenizer.json")).map_err(|x| err("tokenizer.json", x))?;
        let cut = |x| err("truncation", x);
        if let Ok(mut t) = text.parse::<With<Pieces>>() {
            t.with_truncation(Some(truncation)).map_err(cut)?.with_padding(None);
            return Ok(Self::Pieces(Box::new(t)));
        }
        drop(text);
        let mut t = read_tokenizer(dir)?;
        t.with_truncation(Some(truncation)).map_err(cut)?.with_padding(None);
        Ok(Self::Library(Box::new(t)))
    }

    pub(crate) fn encode<'s>(&self, input: impl Into<EncodeInput<'s>>) -> std::result::Result<Encoding, EmbedError> {
        match self {
            Self::Pieces(t) => t.encode(input, true),
            Self::Library(t) => t.encode(input, true),
        }
        .map_err(|x| err("tokenize", x))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokenizers::models::unigram::Unigram;

    fn pieces(vocabulary: &[(&str, f64)], unknown: Option<u32>) -> Pieces {
        let mut text = String::new();
        let ends = vocabulary.iter().map(|(piece, _)| {
            text.push_str(piece);
            text.len() as u32
        });
        let ends = ends.collect();
        Pieces::new(text, ends, vocabulary.iter().map(|p| p.1).collect(), unknown).unwrap()
    }

    fn library(vocabulary: &[(&str, f64)], unknown: Option<u32>) -> Unigram {
        let owned = vocabulary.iter().map(|(piece, score)| (piece.to_string(), *score)).collect();
        Unigram::from(owned, unknown.map(|id| id as usize), false).unwrap()
    }

    /// Numbers that look random and are the same in every run.
    fn dice(mut state: u64) -> impl FnMut(usize) -> usize {
        move |sides| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) as usize % sides
        }
    }

    #[test]
    fn any_vocabulary_cuts_like_the_librarys() {
        let mut roll = dice(7);
        let letters = ['a', 'b', 'c', '▁', 'é', '東', '🙂'];
        let mut failed = 0;
        for round in 0..3_000 {
            let mut word = |most: usize, of: usize| (0..roll(most)).map(|_| letters[roll(of)]).collect::<String>();
            // Few letters and lengths, so that pieces repeat, are empty, contain each other and miss some characters.
            let words: Vec<String> = (0..1 + round % 40).map(|_| word(6, 5)).collect();
            let texts: Vec<String> = (0..20).map(|_| word(14, 7)).collect();
            // In every third round scores are above 0 too, where unknown characters can win against pieces.
            let highest = if round % 3 == 0 { 40.0 } else { 0.0 };
            let mut vocabulary = vec![("<unk>", 0.0), ("<unk>", -1.0)];
            vocabulary.extend(words.iter().map(|w| (w.as_str(), highest - roll(90) as f64 / 2.0)));
            // Mostly the usual piece for unknown characters, sometimes any other, and sometimes none.
            let unknown = match roll(4) {
                0 => None,
                1 => Some(roll(vocabulary.len()) as u32),
                _ => Some(0),
            };
            let (ours, theirs) = (pieces(&vocabulary, unknown), library(&vocabulary, unknown));
            for text in texts
                .iter()
                .map(String::as_str)
                .chain(["", "<unk>", "a<unk>🙂"])
                .chain(words.iter().map(String::as_str))
            {
                let (a, b) = (ours.tokenize(text).ok(), theirs.tokenize(text).ok());
                failed += usize::from(b.is_none());
                assert_eq!(a, b, "{text} with {vocabulary:?} and {unknown:?}");
                assert_eq!(ours.token_to_id(text), theirs.token_to_id(text), "{text} with {vocabulary:?}");
            }
            for id in 0..vocabulary.len() as u32 + 2 {
                assert_eq!(ours.id_to_token(id), theirs.id_to_token(id));
            }
            assert_eq!(ours.get_vocab(), theirs.get_vocab());
        }
        assert!(failed > 0, "no text had an unknown character without a piece for it");
    }

    #[test]
    fn unknown_characters_are_like_the_librarys() {
        // No piece for unknown characters, but every text can be cut without one.
        let none = pieces(&[("a", 0.0), ("ab", 0.0)], None);
        assert_eq!(none.tokenize("aab").unwrap().len(), 2);
        assert!(none.tokenize("aba").is_ok() && none.tokenize("b").is_err());
        // Two unknown characters win against the piece "xy", and are that piece.
        assert_eq!(pieces(&[("<unk>", 30.0), ("xy", 30.0)], Some(0)).tokenize("xy").unwrap()[0].id, 1);
        assert!(Pieces::new("a".into(), vec![1], vec![0.0], Some(1)).is_err());
    }

    const VOCABULARY: &str = r#""vocab":[["<unk>",0],["\u2581a",-1.5],["b",-2],["</s>",0]]"#;

    #[test]
    fn other_vocabularies_are_left_to_the_library() {
        let read = |json: &str| serde_json::from_str::<Pieces>(json).map(|p| p.get_vocab_size()).ok();
        assert_eq!(
            read(&format!(r#"{{"type":"Unigram","unk_id":0,{VOCABULARY},"byte_fallback":false}}"#)),
            Some(4)
        );
        assert_eq!(
            read(&format!(r#"{{"type":"Unigram","unk_id":0,{VOCABULARY},"byte_fallback":true}}"#)),
            None
        );
        assert_eq!(read(&format!(r#"{{"type":"Unigram","unk_id":4,{VOCABULARY}}}"#)), None);
        assert_eq!(read(&format!(r#"{{"type":"Unigram",{VOCABULARY},{VOCABULARY}}}"#)), None);
        assert_eq!(read(&format!(r#"{{{VOCABULARY}}}"#)), None);
        assert_eq!(read(r#"{"type":"Unigram"}"#), None);
        assert_eq!(read(r#"{"type":"WordPiece","unk_token":"[UNK]","vocab":{"[UNK]":0}}"#), None);
    }

    #[test]
    fn whole_tokenizers_cut_pairs_like_the_library() {
        let dir = std::env::temp_dir().join(format!("agent-memory-pieces-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let write = |more: &str| {
            let end = r#"{"id":3,"content":"</s>","single_word":false,"lstrip":false,"rstrip":false,"normalized":false,"special":true}"#;
            let model = format!(r#"{{"type":"Unigram","unk_id":0,{VOCABULARY}{more}}}"#);
            let around = r#""pre_tokenizer":{"type":"Metaspace","replacement":"▁","prepend_scheme":"always","split":true},
                "post_processor":{"type":"RobertaProcessing","sep":["</s>",3],"cls":["</s>",3],"trim_offsets":true,"add_prefix_space":true}"#;
            let json = format!(
                r#"{{"version":"1.0","truncation":null,"padding":null,"added_tokens":[{end}],"normalizer":null,{around},"decoder":null,"model":{model}}}"#
            );
            std::fs::write(dir.join("tokenizer.json"), json).unwrap();
        };
        let cut = |max_length: usize| TruncationParams {
            max_length,
            ..Default::default()
        };
        for max_length in [6, 9, 100] {
            write("");
            let ours = PairTokenizer::load(&dir, cut(max_length)).unwrap();
            assert!(matches!(ours, PairTokenizer::Pieces(_)));
            // The library reads a vocabulary that may fall back to bytes. This one has no pieces for them.
            write(r#","byte_fallback":true"#);
            let theirs = PairTokenizer::load(&dir, cut(max_length)).unwrap();
            assert!(matches!(theirs, PairTokenizer::Library(_)));
            for pair in [("a b", "ab a"), ("", "x"), ("a</s>b", "東東 a a a a a a"), ("a a a a a a a a", "b")] {
                let tokens = ours.encode(pair).unwrap();
                assert_eq!(tokens, theirs.encode(pair).unwrap(), "{pair:?}");
                assert!(tokens.len() <= max_length);
            }
        }
        std::fs::write(dir.join("tokenizer.json"), "{}").unwrap();
        assert!(PairTokenizer::load(&dir, cut(100)).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The real vocabulary, on every line of the texts in `tools/train-keeper`, on this source file, and on
    /// characters of all alphabets in a random order. `SHOW=1` prints how long both take.
    #[test]
    #[ignore = "requires AGENT_MEMORY_VERIFIER_DIR with verifier-v5-multilingual on disk"]
    fn the_verifiers_vocabulary_cuts_like_the_librarys() {
        let dir = std::env::var(crate::verifier::VERIFIER_DIR_ENV).expect("set AGENT_MEMORY_VERIFIER_DIR");
        let dir = Path::new(&dir);
        let truncation = || TruncationParams {
            max_length: 160,
            ..Default::default()
        };
        let ours = PairTokenizer::load(dir, truncation()).unwrap();
        assert!(matches!(ours, PairTokenizer::Pieces(_)), "this verifier has no Unigram vocabulary");
        let mut theirs = read_tokenizer(dir).unwrap();
        theirs.with_truncation(Some(truncation())).unwrap().with_padding(None);
        let theirs = PairTokenizer::Library(Box::new(theirs));

        let tools = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/train-keeper");
        let mut texts: Vec<String> = Vec::new();
        for file in std::fs::read_dir(tools).unwrap().map(|f| f.unwrap().path()) {
            if file.extension().is_some_and(|x| x == "txt") {
                texts.extend(std::fs::read_to_string(file).unwrap().lines().map(String::from));
            }
        }
        texts.push(include_str!("pieces.rs").into());
        let mut roll = dice(11);
        for round in 0..20_000 {
            // One alphabet and its neighbours, or everything mixed.
            let (from, width) = if round % 4 == 0 {
                (32, 0x1_f9ff)
            } else {
                (roll(0x1_f000) + 32, 200)
            };
            let c = |roll: &mut dyn FnMut(usize) -> usize| char::from_u32((from + roll(width)) as u32).unwrap_or(' ');
            texts.push((0..1 + roll(30)).map(|_| if roll(6) == 0 { ' ' } else { c(&mut roll) }).collect());
        }
        let all = |t: &PairTokenizer| {
            let start = std::time::Instant::now();
            let cut: Vec<_> = texts
                .windows(2)
                .map(|w| t.encode((w[0].as_str(), w[1].as_str())).unwrap())
                .collect();
            (cut, start.elapsed())
        };
        let ((a, ours), (b, theirs)) = (all(&ours), all(&theirs));
        for (i, (a, b)) in a.iter().zip(&b).enumerate() {
            assert_eq!(a, b, "{:?}", &texts[i..i + 2]);
        }
        if std::env::var_os("SHOW").is_some() {
            println!("{} pairs: {ours:?}, the library {theirs:?}", a.len());
        }
    }
}
