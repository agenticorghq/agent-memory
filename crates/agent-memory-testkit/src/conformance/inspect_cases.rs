//! Conformance cases of what the inspector reads: how memories stand to each other, and pins.

use super::*;
use crate::backends::BackendKind;

pub(super) fn standing_reads_the_column_and_the_links(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "agt")?;
    let mut w = s(f.store.write(WriteOpts::default()))?;
    let text = [
        "linked old",
        "column old",
        "newer",
        "rival",
        "stale rival",
        "alone",
        "partly updated",
    ];
    let m = s(w.insert_memories(&text.map(|t| mem(&f.ids, t, Kind::Fact, 0))))?;
    let (linked, column, newer, rival, ended, partial) = (m[0], m[1], m[2], m[3], m[4], m[6]);
    s(w.update_memories(&[
        MemoryChange {
            rid: linked,
            valid_to: Some(Some(DAY)),
            ..Default::default()
        },
        MemoryChange {
            rid: column,
            valid_to: Some(Some(DAY)),
            ..Default::default()
        },
        MemoryChange {
            rid: newer,
            supersedes: Some(Some(column)),
            ..Default::default()
        },
        MemoryChange {
            rid: ended,
            valid_to: Some(Some(DAY)),
            ..Default::default()
        },
    ]))?;
    let link = |from, kind, to| Link {
        from,
        kind,
        to,
        weight: 1.0,
        created_at: 1,
    };
    s(w.put_links(&[
        link(newer, LinkType::Supersedes, linked),
        link(newer, LinkType::Supersedes, partial),
        link(rival, LinkType::Contradicts, newer),
        link(ended, LinkType::Contradicts, linked),
        link(newer, LinkType::Related, m[5]),
    ]))?;
    s(w.commit())?;

    let r = s(f.store.read())?;
    let find = |at, standing| -> Result<(Vec<MemRid>, u64), String> {
        let mut q = current(0);
        q.filter.at = at;
        q.standing = Some(standing);
        q.limit = 10;
        let page = s(r.query(&q))?;
        let mut rids: Vec<_> = page.items.iter().map(|m| m.rid).collect();
        rids.sort_unstable();
        Ok((rids, page.total))
    };
    let got = find(TimeSel::Any, Standing::Superseded)?;
    ensure!(got == (vec![linked, column], 2), "superseded: {got:?}");
    for old in [linked, column] {
        let got = find(TimeSel::Any, Standing::Replaces(old))?;
        ensure!(got == (vec![newer], 1), "what replaced {old:?}: {got:?}");
    }
    let got = find(TimeSel::Any, Standing::Replaces(newer))?;
    ensure!(got.0.is_empty(), "nothing replaced the newest: {got:?}");
    let got = find(TimeSel::Any, Standing::Replaces(partial))?;
    ensure!(got.0.is_empty(), "open partly-updated memory is not listed as replaced: {got:?}");
    let got = find(TimeSel::Any, Standing::Contested)?;
    ensure!(got == (vec![linked, newer, rival, ended], 4), "contested at any time: {got:?}");
    let got = find(TimeSel::Current(2 * DAY), Standing::Contested)?;
    ensure!(
        got == (vec![newer, rival], 2),
        "a contradiction with a memory that ended is settled: {got:?}"
    );
    Ok(())
}

pub(super) fn a_pinned_tag_pins(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "agt")?;
    let mut w = s(f.store.write(WriteOpts::default()))?;
    let m = s(w.insert_memories(&["kept", "quoted", "plain"].map(|t| mem(&f.ids, t, Kind::Fact, 0))))?;
    let tag = |rid, tags: &[&str]| MemoryChange {
        rid,
        tags: Some(tags.iter().map(|t| t.to_string()).collect()),
        ..Default::default()
    };
    s(w.update_memories(&[tag(m[0], &["release", PINNED_TAG]), tag(m[1], &["\"pinned\"", "unpinned"])]))?;
    s(w.commit())?;
    let r = s(f.store.read())?;
    let pinned = s(r.pinned(&m, 0))?;
    ensure!(pinned == [m[0]], "only the exact tag pins: {pinned:?}");
    ensure!(s(r.memories(&[m[0]]))?[0].tags == ["release", PINNED_TAG], "the tags are stored");
    Ok(())
}
