//! Reading a recording's chunks back: the events to play, and where a live
//! view's next read starts.
//!
//! A whole read (a recording played from its start) returns every chunk it can
//! read, counting the ones it cannot. A **live** read is a cursor: it returns
//! an unbroken run after `since` and stops at the first chunk that is not
//! there yet, so the next read asks again from that chunk instead of passing
//! it for good. Chunks reach the index out of order (each is compressed and
//! written on its own), so a missing `seq` is usually one still on its way; a
//! gap older than [`GAP_GRACE_MS`] is a chunk that never arrived, and reads
//! pass it.

use futures::StreamExt;
use oxy_observability::ReplayChunkRef;

use oxy_custom_apps::storage::replays;

/// Inflated events one read may return. A two-hour recording of a busy page
/// fits comfortably; past this the tail is cut and the response says so.
const MAX_PLAYBACK_BYTES: usize = 96 * 1024 * 1024;
/// How long a missing `seq` is waited for once a later chunk has landed.
pub(crate) const GAP_GRACE_MS: i64 = 30_000;
/// Chunks fetched from storage at once, in order.
const FETCH_CONCURRENCY: usize = 8;

pub(crate) struct Playback {
    pub events: Vec<serde_json::Value>,
    /// Chunks skipped: gone from storage, unreadable, or never indexed.
    pub missing: usize,
    /// The budget cut the read short.
    pub truncated: bool,
    /// The last chunk whose events were returned, or `since` when none were:
    /// where a live view's next read starts.
    pub last_seq: Option<u32>,
}

/// The chunks a read fetches, in order, and how many gaps it passes. `chunks`
/// are in `seq` order, one per `seq`. Only those after `since`; a live read
/// stops before a gap whose next chunk landed under [`GAP_GRACE_MS`] before
/// `now_ms`.
pub(crate) fn to_fetch(
    chunks: &[ReplayChunkRef],
    since: Option<u32>,
    live: bool,
    now_ms: i64,
) -> (Vec<&ReplayChunkRef>, usize) {
    let mut expected = since.map_or(0, |s| s + 1);
    let (mut out, mut passed) = (Vec::new(), 0);
    for chunk in chunks.iter().filter(|c| since.is_none_or(|s| c.seq > s)) {
        if chunk.seq > expected {
            let fresh = now_ms - chunk.landed_ms < GAP_GRACE_MS;
            if live && fresh {
                break;
            }
            passed += (chunk.seq - expected) as usize;
        }
        out.push(chunk);
        expected = chunk.seq + 1;
    }
    (out, passed)
}

/// Read `chunks` back (see the module doc).
pub(crate) async fn read(
    chunks: &[ReplayChunkRef],
    since: Option<u32>,
    live: bool,
    now_ms: i64,
) -> Playback {
    let (wanted, passed) = to_fetch(chunks, since, live, now_ms);
    let mut out = Playback {
        events: Vec::new(),
        missing: passed,
        truncated: false,
        last_seq: since,
    };
    let mut budget = MAX_PLAYBACK_BYTES;
    // Owned, so the stream's futures borrow nothing (the handlers' futures
    // must be `Send` for any lifetime).
    let wanted: Vec<(u32, String)> = wanted
        .into_iter()
        .map(|c| (c.seq, c.object_key.clone()))
        .collect();
    let mut fetched = futures::stream::iter(wanted)
        .map(|(seq, key)| async move { (seq, replays::get_chunk(&key).await) })
        .buffered(FETCH_CONCURRENCY);
    while let Some((seq, stored)) = fetched.next().await {
        let events = match stored {
            Ok(Some(bytes)) => {
                // The stored size is gzipped; charge a typical 8x inflation so
                // the budget bounds memory, not wire bytes.
                let cost = bytes.len().saturating_mul(8);
                if cost > budget {
                    out.truncated = true;
                    break;
                }
                budget -= cost;
                super::ingest::events_of_stored(&bytes)
            }
            Ok(None) => None,
            Err(e) => {
                tracing::warn!("replay chunk {seq} unreadable: {e}");
                None
            }
        };
        match events {
            Some(events) => {
                out.events.extend(events);
                out.last_seq = Some(seq);
            }
            // A live read stops here and asks for this chunk again next time.
            None if live => break,
            None => out.missing += 1,
        }
    }
    out
}

/// Every event of the chunks at `keys`, in order: what the insights task reads
/// a recording through.
pub(crate) async fn events_for_keys(keys: &[&str]) -> Vec<serde_json::Value> {
    let chunks: Vec<ReplayChunkRef> = keys
        .iter()
        .enumerate()
        .map(|(i, key)| ReplayChunkRef {
            seq: i as u32,
            object_key: (*key).to_string(),
            landed_ms: 0,
        })
        .collect();
    read(&chunks, None, false, 0).await.events
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(seq: u32, landed_ms: i64) -> ReplayChunkRef {
        ReplayChunkRef {
            seq,
            object_key: format!("k{seq}"),
            landed_ms,
        }
    }

    fn seqs(v: &[&ReplayChunkRef]) -> Vec<u32> {
        v.iter().map(|c| c.seq).collect()
    }

    const NOW: i64 = 1_000_000;

    /// Seq 8's row lands after 9's: a live read stops before the gap, so its
    /// next read (from 7) takes 8 and 9 rather than never seeing 8.
    #[test]
    fn a_live_read_waits_at_a_fresh_gap_and_resumes_from_it() {
        let chunks = [
            chunk(6, NOW - 9_000),
            chunk(7, NOW - 8_000),
            chunk(9, NOW - 1_000),
        ];
        let (live, passed) = to_fetch(&chunks, Some(5), true, NOW);
        assert_eq!((seqs(&live), passed), (vec![6, 7], 0));
        let landed = [chunk(8, NOW), chunk(9, NOW - 1_000)];
        let (next, _) = to_fetch(&landed, Some(7), true, NOW + 5_000);
        assert_eq!(seqs(&next), vec![8, 9]);
    }

    /// A chunk that never came (its request lost) does not stall a live view:
    /// once the next one is older than the grace, the read passes the gap.
    #[test]
    fn a_live_read_passes_a_gap_older_than_the_grace() {
        let chunks = [chunk(0, NOW - 60_000), chunk(2, NOW - GAP_GRACE_MS - 1)];
        let (live, passed) = to_fetch(&chunks, None, true, NOW);
        assert_eq!((seqs(&live), passed), (vec![0, 2], 1));
    }

    /// A whole read takes every chunk there is and counts the gaps.
    #[test]
    fn a_whole_read_takes_everything_and_counts_the_gaps() {
        let chunks = [chunk(0, NOW), chunk(1, NOW), chunk(4, NOW)];
        let (whole, passed) = to_fetch(&chunks, None, false, NOW);
        assert_eq!((seqs(&whole), passed), (vec![0, 1, 4], 2));
    }

    /// The first live read starts at seq 0, so a missing first chunk (the full
    /// snapshot, still on its way) is waited for, not skipped.
    #[test]
    fn a_first_live_read_waits_for_the_first_chunk() {
        let chunks = [chunk(1, NOW - 2_000), chunk(2, NOW - 1_000)];
        let (live, _) = to_fetch(&chunks, None, true, NOW);
        assert!(live.is_empty());
    }
}
