use std::time::Duration;

use crate::format::human_bytes;

const NANOS_PER_SECOND: u128 = Duration::from_secs(1).as_nanos();

pub(super) fn lines(
    elapsed: Duration,
    read: u64,
    total: u64,
    done: u64,
    hits: u64,
) -> (String, String) {
    // Cache hits advance the plan without contributing to disk throughput.
    let speed = (u128::from(read) * NANOS_PER_SECOND)
        .checked_div(elapsed.as_nanos())
        .and_then(|value| u64::try_from(value).ok())
        .map_or_else(String::new, |rate| format!(" · {}/s", human_bytes(rate)));
    let io = format!("Read {}{speed} · Cache hits: {hits}", human_bytes(read));
    if total == 0 {
        return (format!("{} done · Total unknown", human_bytes(done)), io);
    }

    let done = done.min(total);
    // Floor rather than round: even one byte left means we aren't at 100%.
    let percent = u128::from(done) * 100 / u128::from(total);
    let progress = format!(
        "{} / {} · {percent}%",
        human_bytes(done),
        human_bytes(total)
    );
    let Some(eta) = remaining(elapsed, done, total - done) else {
        return (progress, io);
    };
    (format!("{progress} · ETA {eta}"), io)
}

fn remaining(elapsed: Duration, done: u64, left: u64) -> Option<String> {
    // Wait out the first second's burst of cache lookups. Round up so an
    // unfinished scan never advertises zero seconds remaining.
    if elapsed.as_secs() == 0 || done == 0 || left == 0 {
        return None;
    }
    let seconds = elapsed
        .as_nanos()
        .checked_mul(u128::from(left))?
        .div_ceil(u128::from(done) * NANOS_PER_SECOND);
    Some(match seconds {
        1..60 => format!("{seconds}s"),
        60..3600 => format!("{}m {:02}s", seconds / 60, seconds % 60),
        3600..86400 => format!("{}h {:02}m", seconds / 3600, seconds / 60 % 60),
        _ => format!("{}d", seconds.div_ceil(86400)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_work_changes_eta_but_not_read_speed() {
        let elapsed = Duration::from_secs(2);
        let (cold, _) = lines(elapsed, 1024, 4096, 1024, 0);
        let (warm, io) = lines(elapsed, 1024, 4096, 2048, 3);
        assert_eq!(cold, "1.00 KiB / 4.00 KiB · 25% · ETA 6s");
        assert_eq!(warm, "2.00 KiB / 4.00 KiB · 50% · ETA 2s");
        assert_eq!(io, "Read 1.00 KiB · 512 B/s · Cache hits: 3");
    }

    #[test]
    fn unknown_total_still_reports_io() {
        let (plan, io) = lines(Duration::from_secs(2), 80, 0, 100, 1);
        assert_eq!(plan, "100 B done · Total unknown");
        assert_eq!(io, "Read 80 B · 40 B/s · Cache hits: 1");
    }

    #[test]
    fn wait_for_a_sample_before_estimating() {
        let (plan, io) = lines(Duration::ZERO, 10, 100, 10, 0);
        assert_eq!(plan, "10 B / 100 B · 10%");
        assert_eq!(io, "Read 10 B · Cache hits: 0");
        assert!(
            !lines(Duration::from_secs(5), 0, 100, 0, 0)
                .0
                .contains("ETA")
        );
        assert!(
            !lines(Duration::from_millis(50), 0, 100, 5, 1)
                .0
                .contains("ETA")
        );
    }

    #[test]
    fn cache_only_completion_clamps_overruns() {
        for done in [100, u64::MAX] {
            let (plan, io) = lines(Duration::from_secs(1), 0, 100, done, 2);
            assert_eq!(plan, "100 B / 100 B · 100%");
            assert_eq!(io, "Read 0 B · 0 B/s · Cache hits: 2");
        }
    }

    #[test]
    fn extremes_never_wrap_or_round_up_to_completion() {
        let max = u64::MAX;
        let (plan, _) = lines(Duration::from_secs(1), max, max, max - 1, 0);
        assert!(plan.ends_with("99% · ETA 1s"));
        let (plan, io) = lines(Duration::MAX, max, max, 1, max);
        assert!(plan.ends_with("0%"));
        assert!(io.ends_with(&format!("Cache hits: {max}")));
        let (_, io) = lines(Duration::from_nanos(1), max, max, 0, 0);
        assert!(!io.contains("/s"));
    }
}
