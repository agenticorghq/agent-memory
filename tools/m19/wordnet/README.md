# Princeton WordNet 3.0 semantic table (`semantic.bin`)

Deterministic offline generator compiling Princeton WordNet 3.0 (`WordNet-3.0.tar.gz`,
SHA-256 `640db279c949a88f61f851dd54ebbb22d003f8b90b85267042ef85a3781d3a52`) into
`crates/agent-memory-core/src/read/recall/decision/lexicon/semantic.bin` alongside
the existing noun-class table `wordnet.bin` and verbatim `LICENSE.txt`.

## Regenerate offline

```bash
archive=/path/to/WordNet-3.0.tar.gz
printf '640db279c949a88f61f851dd54ebbb22d003f8b90b85267042ef85a3781d3a52  %s\n' "$archive" | sha256sum --check
workdir=$(mktemp -d)
tar -xzf "$archive" -C "$workdir" WordNet-3.0/dict WordNet-3.0/LICENSE
resource=crates/agent-memory-core/src/read/recall/decision/lexicon
rustc --edition 2021 -O tools/m19/wordnet/generate_semantic.rs -o "$workdir/generate_semantic"
"$workdir/generate_semantic" "$workdir/WordNet-3.0/dict" "$resource/LICENSE.txt" "$resource/semantic.bin"
```
