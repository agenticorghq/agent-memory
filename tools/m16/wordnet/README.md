# Princeton WordNet 3.0 noun hierarchy

The recall decision can use `instance_of` to check a complete offered noun
phrase against a more general category. It can supply category evidence about an
already supported assertion. The caller establishes the speaker, polarity, and
relationship to the requested fact.

## Regenerate offline

From the repository root, set `archive` to a local copy of the Princeton WordNet
3.0 source distribution, `WordNet-3.0.tar.gz`. The publisher hosts the archive at
<https://wordnetcode.princeton.edu/3.0/WordNet-3.0.tar.gz>.

```bash
archive=/path/to/WordNet-3.0.tar.gz
check=640db279c949a88f61f851dd54ebbb22d003f8b90b85267042ef85a3781d3a52
printf '%s  %s\n' "$check" "$archive" | sha256sum --check
workdir=$(mktemp -d)
tar -xzf "$archive" -C "$workdir" \
    WordNet-3.0/LICENSE \
    WordNet-3.0/dict/data.noun \
    WordNet-3.0/dict/index.sense \
    WordNet-3.0/dict/noun.exc
resource=crates/agent-memory-core/src/read/recall/decision/lexicon
sed 's/[[:blank:]]*$//' "$workdir/WordNet-3.0/LICENSE" > "$workdir/LICENSE.txt"
cmp "$workdir/LICENSE.txt" "$resource/LICENSE.txt"
rustc --edition 2021 -O tools/m16/wordnet/generate.rs -o "$workdir/generate"
"$workdir/generate" "$workdir/WordNet-3.0/dict" "$resource/LICENSE.txt" "$workdir/wordnet.bin"
cmp "$workdir/wordnet.bin" "$resource/wordnet.bin"
```

The generator uses only the pinned dictionary and the standard library. The
full license ships beside the resource and at the end of the resource embedded
in the crate. The build looks up the checked-in table directly.

## Coverage and format

The candidate vocabulary comes from the tagged English noun senses in WordNet
and uses ASCII spellings. A sense with at least five tags and at least 80% of a
noun's tags can represent the offered head. Otherwise, each tagged sense must
reach the same category synset in at most five direct `@` hypernym steps. Each
category synset has tags for the requested noun and a shortest distance of at
least four edges from a root. The runtime can accept a tagged compound when
all of its WordNet senses are synonyms or hyponyms of an eligible final noun.
For a previously unseen two-word compound, a modifier must have at least
three other dictionary heads across at least two meanings in the requested
class. Each example must share a WordNet lexicographer domain with the
modifier. Independently, the head must satisfy the full noun check. Known
exceptional compounds are blocked before interpreting novel combinations.
The requested category can include a determiner and a single noun. The lookup
supports WordNet's noun inflections and rejects ambiguous rewrites.

Unseen words, unrecognized modifiers, and relationships that require deeper
paths can produce misses. WordNet's tag counts come from its source corpora.
They can miss senses common in other domains or more recent English.

`wordnet.bin` starts with a little-endian `u32` record count and the offsets of
all records, followed by the final offset. Records are sorted by key and consist
of the ASCII noun spelling, a zero byte, a one-byte count of class IDs, the
class IDs, and the shared ancestor IDs. IDs are little-endian `u16` values. The
original license text follows the final record. The lookup binary searches the
spelling table and reads only the records needed for that phrase. The reserved
prefix `#` marks a modifier entry. This punctuation cannot appear in an input
word accepted by the classifier.
