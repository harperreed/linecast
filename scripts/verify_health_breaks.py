# ABOUTME: Breaks core/src/appliance_health.rs one way at a time and demands that the named Kani proof fails.
# ABOUTME: Run through scripts/test-verify-health; it restores the file after every break.
"""Shows that each proof in core/src/appliance_health_proofs.rs can fail.

Each break replaces one exact piece of the product file. A piece that no longer
appears is an error: the break is stale and needs the same care as the proof.
"""

import pathlib
import subprocess
import sys

REPO = pathlib.Path(__file__).resolve().parent.parent
PRODUCT = REPO / "core/src/appliance_health.rs"

# (what the break does, the exact text to replace, its replacement, the proof that must fail)
BREAKS = [
    (
        "a health restart's failure count wraps at 255",
        "self.consecutive_failures = self.consecutive_failures.saturating_add(1);\n            self.last_failure = Some(reason);",
        "self.consecutive_failures = self.consecutive_failures.wrapping_add(1);\n            self.last_failure = Some(reason);",
        "a_failed_boot_counts_exactly_once",
    ),
    (
        "a capture stall no longer counts as a failure",
        "Reason::SafeModeRetry | Reason::Planned | Reason::NetworkLost\n",
        "Reason::SafeModeRetry | Reason::Planned | Reason::NetworkLost | Reason::CaptureStalled\n",
        "a_failed_boot_counts_exactly_once",
    ),
    (
        "a panic or watchdog reset is no longer counted at boot",
        "if record.pending.take().is_none() && reset.is_fault() {",
        "if record.pending.take().is_none() && false {",
        "failed_boots_in_a_row_reach_safe_mode",
    ),
    (
        "safe mode starts one failure late",
        "if self.consecutive_failures >= FAILURE_LIMIT {",
        "if self.consecutive_failures > FAILURE_LIMIT {",
        "failed_boots_in_a_row_reach_safe_mode",
    ),
    (
        "a network-outage restart ends safe mode",
        "matches!(self, Reason::SafeModeRetry | Reason::Planned)",
        "matches!(self, Reason::SafeModeRetry | Reason::Planned | Reason::NetworkLost)",
        "safe_mode_is_left_only_on_purpose",
    ),
    (
        "a deliberate restart clears the count instead of leaving it one below the limit",
        "self.consecutive_failures = self.consecutive_failures.min(FAILURE_LIMIT - 1);",
        "self.consecutive_failures = 0;",
        "the_count_never_drops_between_boots",
    ),
    (
        "a deliberate restart forgives one failure instead of leaving safe mode",
        "self.consecutive_failures = self.consecutive_failures.min(FAILURE_LIMIT - 1);",
        "self.consecutive_failures = self.consecutive_failures.saturating_sub(1);",
        "a_deliberate_restart_always_leaves_safe_mode",
    ),
    (
        "an external reset keeps the old record",
        "matches!(self, ResetReason::PowerOn | ResetReason::External)",
        "matches!(self, ResetReason::PowerOn)",
        "classify_boot_is_total",
    ),
    (
        "safe mode retries before its time is up",
        "return if since_start >= SAFE_MODE_RETRY_MS {",
        "return if since_start < SAFE_MODE_RETRY_MS {",
        "safe_mode_feeds_until_its_retry",
    ),
    (
        "waiting for setup restarts the board",
        "            // and the failure count is neither raised nor cleared.\n            return Verdict::Feed;",
        "            // and the failure count is neither raised nor cleared.\n            return Verdict::Restart(Reason::BootTimeout);",
        "setup_mode_only_feeds",
    ),
    (
        "the count clears on the first healthy tick",
        "if healthy_for.is_some_and(|ms| ms >= HEALTHY_CLEAR_MS) {",
        "if healthy_for.is_some() {",
        "the_count_clears_only_after_unbroken_health",
    ),
    (
        "a board without a network counts as healthy",
        "            && inputs.encoder == Encoder::Healthy\n            && inputs.network_up;",
        "            && inputs.encoder == Encoder::Healthy;",
        "the_count_clears_only_after_unbroken_health",
    ),
]


def verify(proof=None):
    """Runs one proof, or all of them; returns (exit code, the script's summary)."""
    done = subprocess.run(
        [str(REPO / "scripts/verify-health")] + ([proof] if proof else []),
        capture_output=True,
        text=True,
        cwd=REPO,
    )
    return done.returncode, done.stdout + done.stderr


def main():
    original = PRODUCT.read_text()
    problems = 0
    try:
        for what, old, new, proof in BREAKS:
            if original.count(old) != 1:
                print(f"FAIL  stale break ({what}): its text appears {original.count(old)} times in {PRODUCT.name}")
                problems += 1
                continue
            PRODUCT.write_text(original.replace(old, new))
            code, summary = verify(proof)
            if code == 1 and f"FAIL  {proof}" in summary:
                print(f"ok    caught: {what} ({proof})")
            else:
                print(f"FAIL  missed: {what}; {proof} exited {code}")
                print(summary)
                problems += 1
    finally:
        PRODUCT.write_text(original)
    proofs = {proof for *_, proof in BREAKS}
    written = (REPO / "core/src/appliance_health_proofs.rs").read_text()
    for line_before, line in zip(written.splitlines(), written.splitlines()[1:]):
        if line.startswith("fn ") and "kani::" in line_before:
            name = line[3 : line.index("(")]
            if name not in proofs:
                print(f"FAIL  no break shows that {name} can fail")
                problems += 1
    code, summary = verify()
    if code != 0:
        print("FAIL  the restored file does not verify")
        print(summary)
        problems += 1
    print("PASS  every proof caught its break" if problems == 0 else f"FAIL  {problems} problem(s)")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
