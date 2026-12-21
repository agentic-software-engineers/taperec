//! Still stretches: where the capture shows no change, found by ffmpeg's `freezedetect`, and squeezed into a
//! short length outside every stretch the tape shapes itself.

use std::time::Duration;

use crate::pace::Still;
use crate::units::{self, Finer};
use crate::warp::{Span, Stretch};

/// How much of a still stretch plays at real speed before the squeeze, so the stillness shows.
pub const LEAD: Duration = Duration::from_millis(500);

/// The still stretches `freezedetect` reports in `metadata` print lines, on the capture's clock. A stretch
/// still at the capture's `end` ends there.
#[must_use]
pub fn parse(output: &str, end: Duration) -> Vec<Stretch> {
    let value = |line: &str, key: &str| {
        line.trim()
            .strip_prefix(key)?
            .strip_prefix('=')
            .and_then(|v| units::seconds(v.trim(), Finer::Truncate))
    };
    let mut stills = Vec::new();
    let mut open: Option<Duration> = None;
    // Pair each reported start with the end that follows it
    for line in output.lines() {
        // Open a stretch at its start
        if let Some(start) = value(line, "lavfi.freezedetect.freeze_start") {
            open = Some(start);
        } else if let Some(stop) = value(line, "lavfi.freezedetect.freeze_end") {
            // Close the open stretch at its end
            if let Some(start) = open.take() {
                stills.push(Stretch { start, end: stop });
            }
        }
    }
    // Run a stretch still at the end to the end
    if let Some(start) = open {
        stills.push(Stretch { start, end });
    }
    stills
}

/// The spans that squeeze `stills` by `still`: each one from [`LEAD`] after its start, with every stretch in
/// `kept` cut out, as long as a piece lasts `after` or more.
#[must_use]
pub fn squeezes(stills: &[Stretch], kept: &[Stretch], still: Still) -> Vec<Span> {
    let Still::Squeeze { after, length } = still else {
        return Vec::new();
    };
    let mut spans = Vec::new();
    // Squeeze what remains of each still stretch once the kept stretches are cut out
    for stretch in stills {
        let mut pieces = vec![(stretch.start + LEAD, stretch.end)];
        // Cut each kept stretch out of the pieces
        for keep in kept {
            pieces = pieces
                .into_iter()
                .flat_map(|(start, end)| [(start, end.min(keep.start)), (start.max(keep.end), end)])
                .filter(|(start, end)| start < end)
                .collect();
        }
        spans.extend(
            pieces
                .into_iter()
                .filter(|(start, end)| end.saturating_sub(*start) >= after)
                .map(|(start, end)| Span { start, end, length }),
        );
    }
    spans.sort_by_key(|span| span.start);
    spans
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(s: u64) -> Duration {
        Duration::from_secs(s)
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn stretch(start: Duration, end: Duration) -> Stretch {
        Stretch { start, end }
    }

    // Still stretches pair each start with its end, and a stretch still at the end runs to it.
    #[test]
    fn stills_pair_starts_with_ends() {
        let output = "frame:60 pts:2000 pts_time:2\nlavfi.freezedetect.freeze_start=0.5\n\
                      frame:90 pts:3000 pts_time:3\nlavfi.freezedetect.freeze_duration=4.25\n\
                      lavfi.freezedetect.freeze_end=4.75\n\
                      frame:300 pts:10000 pts_time:10\nlavfi.freezedetect.freeze_start=8\n";

        let stills = parse(output, secs(12));

        assert_eq!(
            stills,
            [stretch(ms(500), ms(4750)), stretch(secs(8), secs(12))]
        );
    }

    // Empty output yields an empty list of still stretches.
    #[test]
    fn empty_output_yields_empty_stills() {
        let stills = parse("", secs(12));

        assert_eq!(stills, []);
    }

    // A still stretch is squeezed from its lead on, into the pace's length.
    #[test]
    fn a_still_stretch_squeezes_after_its_lead() {
        let still = Still::Squeeze {
            after: secs(2),
            length: ms(500),
        };

        let squeezed = squeezes(&[stretch(secs(10), secs(17))], &[], still);

        assert_eq!(
            squeezed,
            [Span {
                start: ms(10_500),
                end: secs(17),
                length: ms(500),
            }]
        );
    }

    // A pace with the squeeze off plays every still stretch at real speed.
    #[test]
    fn a_squeeze_off_plays_still_stretches_at_real_speed() {
        let squeezed = squeezes(&[stretch(secs(10), secs(17))], &[], Still::Off);

        assert_eq!(squeezed, []);
    }

    // The stretches the tape keeps split a still stretch, and pieces shorter than `after` play at real speed.
    #[test]
    fn kept_stretches_split_a_still_stretch() {
        let still = Still::Squeeze {
            after: secs(2),
            length: ms(500),
        };

        let squeezed = squeezes(
            &[stretch(secs(10), secs(30))],
            &[stretch(secs(15), secs(16)), stretch(ms(26_500), secs(29))],
            still,
        );

        let pieces: Vec<(Duration, Duration)> = squeezed.iter().map(|s| (s.start, s.end)).collect();
        assert_eq!(pieces, [(ms(10_500), secs(15)), (secs(16), ms(26_500))]);
    }
}
