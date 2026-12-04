---
name: verify-health
description: Proves the reboot-loop and safe-mode promises of the appliance health supervisor with Kani, for every input. Use after any change to core/src/appliance_health.rs, core/src/appliance_health_proofs.rs, or the restart, begin, store and load functions in firmware/src/health.rs, and before trusting a change to failure counting, safe mode, restart reasons or reset reasons.
---

# Verify the health supervisor's safe-mode promises

## The promise and the harm

**Promise.** Three failed boots in a row put the board in safe mode. The board leaves safe mode only on purpose, and a deliberate restart always leaves it.

**Harm when it breaks.** A faulty image reboots forever, or safe mode ends by itself. Either way the board drops off the network, and nobody can send it an over-the-air update.

Unit tests check single cases. This check covers every boot record, every restart reason, every reset reason and every clock value.

## Does your change touch it?

Run this from the repository root:

```
git log --oneline e114e89..HEAD -- core/src/appliance_health.rs firmware/src/health.rs
git status --short core/src/appliance_health.rs core/src/appliance_health_proofs.rs firmware/src/health.rs
```

If both print nothing, the verified code is unchanged since the sync commit. If either prints a line, run the check and read "Keep the proofs in step".

**Sync commit: `e114e89`.** The proofs described the covered code at this commit.

## Run it

```
scripts/verify-health
```

It takes about 30 seconds. Exit 0 means every proof holds. Exit 1 means a proof failed. Exit 2 means setup is missing; the message names the command to run.

First-time setup: `mise install`, then `mise run kani-toolchain`. The second command downloads Kani's CBMC bundle into `~/.kani` and one pinned nightly toolchain into rustup.

The tool is Kani 0.68.0, pinned in `mise.toml`. Kani is a model checker that reads the compiled Rust. The proofs run the real functions, not a copy of them.

## What each proof covers

The proofs live in `core/src/appliance_health_proofs.rs`. The covered code is in `core/src/appliance_health.rs`.

| Proof | Plain statement | Covered code |
| --- | --- | --- |
| `classify_boot_is_total` | Any 16 bytes of RTC memory and any reset give a record without a panic. Safe mode is selected exactly at `FAILURE_LIMIT`. A power-on or external reset starts a fresh record. | `classify_boot`, `BootRecord::decode`, `BootRecord::mode`, `BootRecord::fresh`, `ResetReason::starts_fresh` |
| `a_failed_boot_counts_exactly_once` | Every failed boot adds exactly one to the count. The count stops at 255 and never wraps. A restart that hangs and ends in the watchdog still counts once. | `BootRecord::request_restart`, `BootRecord::encode`, `classify_boot`, `Reason::is_failure`, `ResetReason::is_fault` |
| `failed_boots_in_a_row_reach_safe_mode` | From any record, `FAILURE_LIMIT` failed boots in a row end in safe mode. | The same functions, over three boots |
| `safe_mode_is_left_only_on_purpose` | After a safe-mode boot, the next boot is safe mode too. The exceptions are a power loss, `SafeModeRetry` and `Planned`. Those two leave the count at `FAILURE_LIMIT - 1`. | `BootRecord::request_restart`, `Reason::leaves_safe_mode`, `classify_boot` |
| `a_deliberate_restart_always_leaves_safe_mode` | After `SafeModeRetry` or `Planned`, the next boot is normal, whatever the count was. The operator's Resume and an update from safe mode always work. | `BootRecord::request_restart`, `Reason::leaves_safe_mode`, `classify_boot` |
| `the_count_never_drops_between_boots` | Between boots, the count drops only by a deliberate restart out of safe mode or a power loss. | The same functions |
| `safe_mode_feeds_until_its_retry` | In safe mode the supervisor feeds the watchdog until `SAFE_MODE_RETRY_MS`. Then it asks for `SafeModeRetry` and nothing else. It never changes the record. | `Supervisor::tick`, safe-mode branch |
| `setup_mode_only_feeds` | Waiting for USB setup never restarts the board and never changes the record. | `Supervisor::tick`, setup branch |
| `the_count_clears_only_after_unbroken_health` | In normal mode the count clears only after `HEALTHY_CLEAR_MS` of unbroken health. Health means capture ok, encoder healthy and network up. The supervisor never asks for a deliberate restart. | `Supervisor::tick`, `Supervisor::lasting` |

A failed boot is one of two things. The first is `health::restart` with a reason that counts: `BootFailed`, `BootTimeout`, `CaptureStalled`, `EncoderTerminal`, `SocketCloseFailed` or `PublicationExhausted`. The second is a reset nobody asked for: `Panic`, `IntWdt`, `TaskWdt`, `OtherWdt`, `Brownout` or `CpuLockup`.

The proofs name those lists themselves, at the top of the proofs file. They do not call `is_failure`, `is_fault`, `leaves_safe_mode` or `starts_fresh`. A change to one of those four functions fails a proof on purpose.

`next_boot` in the proofs file is the only hand-written model. It copies the call order of `firmware/src/health.rs`: `restart` calls `request_restart` and stores `encode()`, the chip resets, and `begin` calls `classify_boot` on the stored bytes. If that order changes in `health.rs`, change `next_boot` to match.

## Scope: what a pass does not tell you

- **No bounds on values.** Every proof covers all values of its inputs. `the_count_clears_only_after_unbroken_health` covers any number of ticks by induction: it starts from any supervisor state.
- **One bound on length.** `failed_boots_in_a_row_reach_safe_mode` runs exactly `FAILURE_LIMIT` boots. The single-boot proofs carry the argument for longer runs.
- **The checksum is replaced.** Kani cannot run `crc32fast`'s SIMD code, so `checksum_stand_in` replaces `crc32fast::hash`. The unit test `decode_rejects_any_flipped_bit_and_unwritten_memory` checks that the real CRC rejects damaged memory.
- **The clock is assumed monotonic.** The induction over ticks assumes `now_ms` never goes backward.
- **`firmware/src/health.rs` is not verified.** The check does not see the atomics, the watchdog, the boot deadline timer or the mapping from `esp_reset_reason()`. It assumes that `begin` runs first at boot and that `restart` is the only restart path.
- **One known race is outside the check.** In `supervise`, a clear stored at the same instant as another task's `restart` can drop that restart's reason. The comment above `store(&record)` in `supervise` describes it.
- **No liveness.** The check does not prove that a faulty appliance restarts. The unit tests cover the capture, encoder and network deadlines.
- **By design, not a failure:** a fault that appears after five healthy minutes never reaches safe mode, and `NetworkLost` restarts never count.

## When a proof fails

1. Read the "Failed checks" lines. Each one names the proof and the assertion.
2. Get the values:

   ```
   scripts/verify-health --trace <proof name>
   ```

   The values come in the order the proof asks for them, top to bottom through its helpers. For `any_running_record()` that is `boot_count`, `consecutive_failures`, whether `last_failure` is set, its index in `Reason::ALL` when set, and the index of `last_reset` in `ResetReason::ALL`. For `any_end()` it is whether the end is a restart, then the reason's index when it is. For `any_reset()` it is the index in `ResetReason::ALL`.
3. Retell the values as steps in the code's words. Example: "The record holds 253 failures. The firmware calls `restart(BootFailed)`. The chip reports `Brownout`. The next boot holds 255 failures, not 254."
4. Decide which side is wrong:
   - **A real bug.** The steps can happen on the board, and the result breaks the promise. Report the steps. Fix the product code only when the task includes that fix.
   - **An intended change.** The task changed a rule on purpose, such as a new restart reason or a new limit. Follow "Keep the proofs in step".
   - **A modeling error.** The steps cannot happen on the board. An example is a record with a pending reason while the boot runs. Fix the proof's assumption and say why the case is impossible.
5. Never weaken an assertion only to make the check pass.

A "Cover cases not reached" failure means an assumption excluded the case the proof is about. Fix the assumption.

## Keep the proofs in step

If a change to the covered code is intended:

1. Change the statement in `core/src/appliance_health_proofs.rs` first. For a new `Reason` or `ResetReason`, add it to `counts`, `deliberate`, `fault` or `power_lost` when it belongs there. `any_reason` and `any_reset` pick from `Reason::ALL` and `ResetReason::ALL`, so add the new value to that array too.
2. Run `scripts/verify-health` until it passes.
3. Run `scripts/test-verify-health`. It breaks `appliance_health.rs` twelve ways, one at a time, and demands that the named proof fails. It takes about two minutes and needs a committed `appliance_health.rs`. Each break lives in `scripts/verify_health_breaks.py` as exact text. If the script reports a stale break, update that text. If you add a proof, add a break that makes it fail.
4. Update the table and the scope list in this file when they change.
5. Move the sync commit forward. Do this only after you have read the covered functions at the new commit and confirmed that the table and `next_boot` still describe them. Replace the hash in both places in this file.

`scripts/check` does not run this check. Run it yourself.
