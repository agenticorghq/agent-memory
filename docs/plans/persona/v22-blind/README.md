# The v2.2 blind set

Eight new persona histories (`scenes-a.rs`, `scenes-b.rs`, 352 checks), written on 2026-12-22 to compare `main`
(`0b7defb`) with `v2.2/performance-intelligence-ui`.

- **Author:** a Claude session that got only [the brief](brief.md). It was told not to open this repository, the earlier
  persona sets or the training tools.
- **Second reader:** another fresh session with the same limits checked that every expected answer is
  fair, before any scoring. It corrected one wording. The brief first allowed an event on day 5, which
  the replay cannot order; three such days were moved to day 6, with no change of text.
- **Both are language models** of the same family as the one that built v2.2, so the wording may share habits
  with it. The replay and the kinds of question are those of the earlier sets; only the text is new.

## Fixed before scoring

- The files are sealed by `../v22-blind.sha256` and committed before the first run.
- Each build is scored once: both verifiers, with and without verification on read, SQLite, real server, seed and
  options as for `m19-independent` (`--split audit --personas 4 --backend sqlite --server --vectors on`).
- Reported per row, over both files: checks passed of 352, and questions answered although memory has no
  answer (`injected`).
- **v2.2 is no worse than `main`** when no row passes fewer checks and no row answers more questions that have
  no answer. Otherwise the cause is found and reported before a merge.
- Nothing in the histories is changed after the first run, also when an expected answer turns out to be
  debatable.
