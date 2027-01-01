// ABOUTME: The line input's gain at runtime: loads the persisted dB from NVS, owns the codec's I2C bus after boot,
// ABOUTME: writes the PGA register with read-back on change, and publishes the live register for /api/metrics.
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Mutex, TryLockError};

use anyhow::{anyhow, Context, Result};
use esp_idf_svc::hal::i2c::I2cDriver;
use esp_idf_svc::nvs::{EspDefaultNvsPartition, EspNvs, NvsDefault};
use esp_shazam_core::input_gain::InputGain;

const NAMESPACE: &str = "input";
const KEY: &str = "gain_db";

/// Register 0x09 as last written and read back: the one live gain, read by `Handle::gain` and
/// `/api/metrics`' `settings.pga_gain`.
pub static LIVE_REGISTER: AtomicU8 = AtomicU8::new(0);

/// Why `Handle::apply` stopped. Only `Persist` leaves a changed gain behind.
#[derive(Debug)]
pub enum ApplyError {
    /// Another apply holds the codec bus; nothing changed.
    Busy,
    /// The codec refused the register or read back another value; the previous gain stays live.
    Codec(anyhow::Error),
    /// The codec took `applied` and it is live, but NVS did not save it: the next boot restores the saved value.
    Persist {
        applied: InputGain,
        source: anyhow::Error,
    },
}

/// The persisted gain, or the build's `pga_gain` register when nothing is saved or the saved value is not a step.
pub fn load(
    partition: EspDefaultNvsPartition,
    fallback_register: u8,
) -> Result<(EspNvs<NvsDefault>, InputGain)> {
    let nvs = EspNvs::new(partition, NAMESPACE, true).context("input gain NVS namespace")?;
    let fallback = InputGain::from_register(fallback_register).unwrap_or_else(|| {
        log::warn!(
            "input gain: configured register 0x{fallback_register:02x} is not a valid step; using 0 dB"
        );
        InputGain::ZERO
    });
    let gain = match nvs.get_u8(KEY) {
        Ok(Some(db)) => InputGain::from_db(db).unwrap_or_else(|error| {
            log::warn!(
                "input gain: saved {db} dB is not usable ({error}); using {} dB",
                fallback.db()
            );
            fallback
        }),
        Ok(None) => fallback,
        Err(error) => {
            log::warn!(
                "input gain: cannot read the saved value ({error}); using {} dB",
                fallback.db()
            );
            fallback
        }
    };
    Ok((nvs, gain))
}

struct GainHardware {
    i2c: I2cDriver<'static>,
    nvs: EspNvs<NvsDefault>,
}

pub struct Handle {
    // One mutex serializes codec write + LIVE_REGISTER + NVS persist so concurrent applies cannot
    // interleave and leave live hardware gain and NVS out of sync.
    hw: Mutex<GainHardware>,
}

impl Handle {
    /// `gain` is what the codec setup already wrote at boot.
    pub fn new(i2c: I2cDriver<'static>, nvs: EspNvs<NvsDefault>, gain: InputGain) -> Self {
        LIVE_REGISTER.store(gain.register(), Ordering::Relaxed);
        Handle {
            hw: Mutex::new(GainHardware { i2c, nvs }),
        }
    }

    pub fn gain(&self) -> InputGain {
        InputGain::from_register(LIVE_REGISTER.load(Ordering::Relaxed))
            .expect("LIVE_REGISTER holds a register an InputGain produced")
    }

    /// Writes the codec first and persists only a value the codec read back; a failed write leaves the old gain.
    pub fn apply(&self, gain: InputGain) -> Result<(), ApplyError> {
        let mut hw = match self.hw.try_lock() {
            Ok(guard) => guard,
            Err(TryLockError::WouldBlock) => return Err(ApplyError::Busy),
            Err(TryLockError::Poisoned(_)) => {
                return Err(ApplyError::Codec(anyhow!("input gain state poisoned")))
            }
        };
        let previous = LIVE_REGISTER.load(Ordering::Relaxed);
        if let Err(error) = crate::codec::set_pga_gain(&mut hw.i2c, gain.register()) {
            // If the write took effect before readback failed, best-effort restore the previous gain.
            if let Err(rollback) = crate::codec::set_pga_gain(&mut hw.i2c, previous) {
                log::warn!(
                    "input gain: rollback to 0x{previous:02x} failed after codec error: {rollback:#}"
                );
            }
            return Err(ApplyError::Codec(error));
        }
        LIVE_REGISTER.store(gain.register(), Ordering::Relaxed);
        hw.nvs
            .set_u8(KEY, gain.db())
            .map_err(|source| ApplyError::Persist {
                applied: gain,
                source: source.into(),
            })?;
        log::info!(
            "input gain: {} dB (register 0x{:02x}) applied and saved",
            gain.db(),
            gain.register()
        );
        Ok(())
    }
}
