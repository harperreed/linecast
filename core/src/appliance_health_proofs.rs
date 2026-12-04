// ABOUTME: Kani proofs that failed boots always end in safe mode and that safe mode is left only on
// ABOUTME: purpose. Compiled only by `cargo kani` (scripts/verify-health); see .claude/skills/verify-health.

use super::*;

// The proofs state which codes count on their own, without calling `Reason::is_failure`,
// `Reason::leaves_safe_mode`, `ResetReason::is_fault` or `ResetReason::starts_fresh`: a change to
// one of those must fail a proof until the statement here changes with it.

// Each `kani::cover!` names a case its proof must reach. scripts/verify-health fails when one is
// not reached, so an assumption that rules every case out cannot pass as a proof.

/// A health restart for this reason counts toward safe mode.
fn counts(reason: Reason) -> bool {
    matches!(
        reason,
        Reason::BootFailed
            | Reason::BootTimeout
            | Reason::CaptureStalled
            | Reason::EncoderTerminal
            | Reason::SocketCloseFailed
            | Reason::PublicationExhausted
    )
}

/// The two restarts that are allowed to end safe mode.
fn deliberate(reason: Reason) -> bool {
    matches!(reason, Reason::SafeModeRetry | Reason::Planned)
}

/// A reset nobody asked for.
fn fault(reset: ResetReason) -> bool {
    matches!(
        reset,
        ResetReason::Panic
            | ResetReason::IntWdt
            | ResetReason::TaskWdt
            | ResetReason::OtherWdt
            | ResetReason::Brownout
            | ResetReason::CpuLockup
    )
}

/// RTC memory is not trusted after these: the record starts again.
fn power_lost(reset: ResetReason) -> bool {
    matches!(reset, ResetReason::PowerOn | ResetReason::External)
}

/// Stands in for `crc32fast::hash`, whose SIMD code Kani cannot run. The proofs need only what
/// any checksum gives: the same bytes hash to the same word, and every 12-byte body has a word
/// that matches. That the real CRC rejects damaged memory is left to the unit test
/// `decode_rejects_any_flipped_bit_and_unwritten_memory`.
fn checksum_stand_in(bytes: &[u8]) -> u32 {
    let mut sum = 0u32;
    let mut at = 0;
    while at < bytes.len() {
        sum = sum.rotate_left(5) ^ u32::from(bytes[at]);
        at += 1;
    }
    sum
}

fn any_reason() -> Reason {
    let index: usize = kani::any();
    kani::assume(index < Reason::ALL.len());
    Reason::ALL[index]
}

fn any_optional_reason() -> Option<Reason> {
    if kani::any() {
        Some(any_reason())
    } else {
        None
    }
}

fn any_reset() -> ResetReason {
    let index: usize = kani::any();
    kani::assume(index < ResetReason::ALL.len());
    ResetReason::ALL[index]
}

/// Any record a running boot can hold: `classify_boot` always clears `pending`
/// (`classify_boot_is_total` proves it), and every other field is free.
fn any_running_record() -> BootRecord {
    BootRecord {
        boot_count: kani::any(),
        consecutive_failures: kani::any(),
        pending: None,
        last_failure: any_optional_reason(),
        last_reset: any_reset(),
    }
}

/// How a boot ends.
#[derive(Clone, Copy)]
enum End {
    /// `health::restart(reason)`: the firmware asked.
    Restart(Reason),
    /// The chip reset with nothing recorded: a panic, a watchdog, a brownout, a pulled plug.
    Unrequested,
}

fn any_end() -> End {
    if kani::any() {
        End::Restart(any_reason())
    } else {
        End::Unrequested
    }
}

/// One boot's end and the next boot's start, as `firmware/src/health.rs` runs them: `restart`
/// calls `request_restart` and stores the encoded record, the chip resets, `begin` calls
/// `classify_boot` on the stored bytes.
fn next_boot(mut record: BootRecord, end: End, reset: ResetReason) -> (BootRecord, Mode) {
    if let End::Restart(reason) = end {
        record.request_restart(reason);
    }
    classify_boot(&record.encode(), reset)
}

/// This end is a failed boot: it must count.
fn failed(end: End, reset: ResetReason) -> bool {
    match end {
        End::Restart(reason) => counts(reason),
        End::Unrequested => fault(reset),
    }
}

fn any_inputs() -> Inputs {
    Inputs {
        boot_complete: kani::any(),
        capture: Capture::from_code(kani::any()),
        encoder: Encoder::from_code(kani::any()),
        network_up: kani::any(),
    }
}

/// Any supervisor state at all, reachable or not.
fn any_supervisor(mode: Mode) -> Supervisor {
    Supervisor {
        mode,
        started_ms: kani::any(),
        healthy_since_ms: kani::any(),
        encoder_bad_since_ms: kani::any(),
        network_down_since_ms: kani::any(),
    }
}

fn healthy(inputs: Inputs) -> bool {
    inputs.boot_complete
        && inputs.capture == Capture::Ok
        && inputs.encoder == Encoder::Healthy
        && inputs.network_up
}

/// Whatever RTC memory holds and whatever reset the chip, `classify_boot` returns without a
/// panic, selects safe mode exactly at the limit, and leaves no pending reason behind.
#[kani::proof]
#[kani::stub(crc32fast::hash, checksum_stand_in)]
#[kani::unwind(17)]
fn classify_boot_is_total() {
    let bytes: [u8; RECORD_BYTES] = kani::any();
    let reset = any_reset();
    let (record, mode) = classify_boot(&bytes, reset);
    kani::cover!(mode == Mode::Safe, "kept bytes select safe mode");
    assert!(record.pending.is_none());
    assert!(mode != Mode::Setup);
    assert_eq!(
        mode == Mode::Safe,
        record.consecutive_failures >= FAILURE_LIMIT
    );
    if power_lost(reset) {
        assert_eq!(record, BootRecord::fresh(reset));
        assert!(mode == Mode::Normal);
    }
}

/// Every failed boot raises the count by exactly one (it stops at 255, never wraps), whatever
/// reset the chip reports afterwards, short of losing power.
#[kani::proof]
#[kani::stub(crc32fast::hash, checksum_stand_in)]
#[kani::unwind(17)]
fn a_failed_boot_counts_exactly_once() {
    let record = any_running_record();
    let (end, reset) = (any_end(), any_reset());
    kani::assume(failed(end, reset) && !power_lost(reset));
    let (next, mode) = next_boot(record, end, reset);
    kani::cover!(
        matches!(end, End::Restart(_)),
        "a health restart fails the boot"
    );
    kani::cover!(
        matches!(end, End::Unrequested),
        "a fault reset fails the boot"
    );
    assert_eq!(
        next.consecutive_failures,
        record.consecutive_failures.saturating_add(1)
    );
    if record.consecutive_failures >= FAILURE_LIMIT - 1 {
        assert!(mode == Mode::Safe);
    }
}

/// The headline: from any record, `FAILURE_LIMIT` failed boots in a row end in safe mode.
#[kani::proof]
#[kani::stub(crc32fast::hash, checksum_stand_in)]
#[kani::unwind(17)]
fn failed_boots_in_a_row_reach_safe_mode() {
    let mut record = any_running_record();
    let mut mode = record.mode();
    for _ in 0..FAILURE_LIMIT {
        let (end, reset) = (any_end(), any_reset());
        kani::assume(failed(end, reset) && !power_lost(reset));
        (record, mode) = next_boot(record, end, reset);
    }
    kani::cover!(true, "the failed boots can happen");
    assert!(mode == Mode::Safe);
}

/// A boot in safe mode is followed by another, unless power was lost or the restart was one of
/// the two deliberate ones. A deliberate one leaves the count one below the limit, so a single
/// failure returns to safe mode.
#[kani::proof]
#[kani::stub(crc32fast::hash, checksum_stand_in)]
#[kani::unwind(17)]
fn safe_mode_is_left_only_on_purpose() {
    let record = any_running_record();
    kani::assume(record.mode() == Mode::Safe);
    let (end, reset) = (any_end(), any_reset());
    let (next, mode) = next_boot(record, end, reset);
    kani::cover!(
        mode != Mode::Safe && !power_lost(reset),
        "a deliberate restart leaves safe mode"
    );
    if mode != Mode::Safe {
        let on_purpose = matches!(end, End::Restart(reason) if deliberate(reason));
        assert!(power_lost(reset) || on_purpose);
        if !power_lost(reset) {
            assert_eq!(next.consecutive_failures, FAILURE_LIMIT - 1);
        }
    }
}

/// The operator's Resume, the retry timer and an update all get what they ask for: after a
/// deliberate restart the next boot is normal, whatever the count was, and one failure from safe mode
/// at most.
#[kani::proof]
#[kani::stub(crc32fast::hash, checksum_stand_in)]
#[kani::unwind(17)]
fn a_deliberate_restart_always_leaves_safe_mode() {
    let record = any_running_record();
    let (reason, reset) = (any_reason(), any_reset());
    kani::assume(deliberate(reason) && !power_lost(reset));
    let (next, mode) = next_boot(record, End::Restart(reason), reset);
    kani::cover!(
        record.mode() == Mode::Safe,
        "the restart starts in safe mode"
    );
    assert!(mode == Mode::Normal);
    assert_eq!(
        next.consecutive_failures,
        record.consecutive_failures.min(FAILURE_LIMIT - 1)
    );
}

/// Between boots the count never drops, except by a deliberate restart out of safe mode or a
/// loss of power. (Inside a boot only the supervisor lowers it: see the two proofs below.)
#[kani::proof]
#[kani::stub(crc32fast::hash, checksum_stand_in)]
#[kani::unwind(17)]
fn the_count_never_drops_between_boots() {
    let record = any_running_record();
    let (end, reset) = (any_end(), any_reset());
    kani::assume(!power_lost(reset));
    let (next, _) = next_boot(record, end, reset);
    kani::cover!(
        next.consecutive_failures < record.consecutive_failures,
        "the count drops"
    );
    if next.consecutive_failures < record.consecutive_failures {
        assert!(matches!(end, End::Restart(reason) if deliberate(reason)));
        assert!(record.mode() == Mode::Safe);
        assert_eq!(next.consecutive_failures, FAILURE_LIMIT - 1);
    }
}

/// In safe mode the supervisor never judges the appliance: it feeds the watchdog until the retry
/// time, then asks for `SafeModeRetry` and nothing else, and it never touches the record.
#[kani::proof]
fn safe_mode_feeds_until_its_retry() {
    let mut supervisor = any_supervisor(Mode::Safe);
    let started_ms = supervisor.started_ms;
    let mut record = any_running_record();
    let kept = record;
    let now_ms: u64 = kani::any();
    match supervisor.tick(now_ms, any_inputs(), &mut record) {
        Verdict::Feed => {
            kani::cover!(true, "safe mode feeds");
            assert!(now_ms.saturating_sub(started_ms) < SAFE_MODE_RETRY_MS);
        }
        Verdict::Restart(reason) => {
            kani::cover!(true, "safe mode retries");
            assert!(reason == Reason::SafeModeRetry);
            assert!(now_ms.saturating_sub(started_ms) >= SAFE_MODE_RETRY_MS);
        }
    }
    assert_eq!(record, kept);
    assert!(supervisor.mode == Mode::Safe);
}

/// Waiting for USB setup never restarts the board and never touches the record.
#[kani::proof]
fn setup_mode_only_feeds() {
    let mut supervisor = any_supervisor(Mode::Setup);
    let mut record = any_running_record();
    let kept = record;
    let verdict = supervisor.tick(kani::any(), any_inputs(), &mut record);
    assert!(verdict == Verdict::Feed);
    assert_eq!(record, kept);
    assert!(supervisor.mode == Mode::Setup);
}

/// One tick of normal operation, from any supervisor state. The healthy clock keeps its start
/// only across a healthy tick and otherwise restarts or stops, so by induction over ticks
/// `healthy_since_ms` is the start of an unbroken healthy run. The record changes only by
/// clearing the count, and only when that run has lasted `HEALTHY_CLEAR_MS` and this tick feeds.
/// The supervisor never asks for a deliberate restart, and no tick changes the mode.
#[kani::proof]
fn the_count_clears_only_after_unbroken_health() {
    let mut supervisor = any_supervisor(Mode::Normal);
    let healthy_since_before = supervisor.healthy_since_ms;
    let mut record = any_running_record();
    let kept = record;
    let now_ms: u64 = kani::any();
    let inputs = any_inputs();
    let verdict = supervisor.tick(now_ms, inputs, &mut record);

    assert!(supervisor.mode == Mode::Normal);
    match supervisor.healthy_since_ms {
        None => assert!(!healthy(inputs)),
        Some(since) => {
            assert!(healthy(inputs));
            assert!(healthy_since_before == Some(since) || since == now_ms);
        }
    }
    kani::cover!(record != kept, "the count clears");
    kani::cover!(
        matches!(verdict, Verdict::Restart(_)),
        "normal operation restarts"
    );
    if record != kept {
        assert_eq!(
            record,
            BootRecord {
                consecutive_failures: 0,
                ..kept
            }
        );
        assert!(verdict == Verdict::Feed);
        let since = supervisor.healthy_since_ms.unwrap();
        assert!(now_ms.saturating_sub(since) >= HEALTHY_CLEAR_MS);
    }
    if let Verdict::Restart(reason) = verdict {
        assert!(!deliberate(reason));
    }
}
