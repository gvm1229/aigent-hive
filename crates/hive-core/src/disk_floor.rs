//! Free-space floor for new automatic work (OV170-188).
//!
//! Hive starts no new automatic work (worker slot, loop iteration, resumed run) while a drive it
//! writes to has less free space than 10% of that drive's total size. The floor is a share of the
//! drive, never a fixed size, so it fits every user's disk. Work the user typed, work already
//! running and the backups taken before an update or restore are never stopped by it.

use serde::Serialize;

/// The floor: free space below this share of the drive's total size stops new automatic work.
pub const DISK_FLOOR_PERCENT: u64 = 10;
/// Refusal when a drive is below the floor.
pub const DISK_FLOOR_CODE: &str = "hive.disk-floor";
/// Refusal when free space could not be measured; new automatic work waits for a measurement.
pub const DISK_UNMEASURED_CODE: &str = "hive.disk-unmeasured";

/// One drive's free and total bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct DiskSpace {
    pub available_bytes: u64,
    pub total_bytes: u64,
}

impl DiskSpace {
    /// The free bytes the floor asks for on this drive (10% of its total, rounded up).
    #[must_use]
    pub const fn floor_bytes(&self) -> u64 {
        self.total_bytes.div_ceil(100 / DISK_FLOOR_PERCENT)
    }

    /// Whether free space is at or above the floor. A drive reporting no size is not measured.
    #[must_use]
    pub const fn meets_floor(&self) -> bool {
        // available / total >= 10 / 100, without overflow for any u64 pair.
        self.total_bytes > 0
            && (self.available_bytes as u128) * 100
                >= (self.total_bytes as u128) * DISK_FLOOR_PERCENT as u128
    }

    /// Free space as a whole percent of the drive, rounded down.
    #[must_use]
    pub fn free_percent(&self) -> u64 {
        if self.total_bytes == 0 {
            return 0;
        }
        let percent = u128::from(self.available_bytes.min(self.total_bytes)) * 100
            / u128::from(self.total_bytes);
        u64::try_from(percent).unwrap_or(100)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn space(available_bytes: u64, total_bytes: u64) -> DiskSpace {
        DiskSpace {
            available_bytes,
            total_bytes,
        }
    }

    #[test]
    fn the_floor_is_ten_percent_of_the_drive() {
        assert!(space(10, 100).meets_floor());
        assert!(!space(9, 100).meets_floor());
        assert!(space(100_000_000_000, 1_000_000_000_000).meets_floor());
        assert!(!space(99_999_999_999, 1_000_000_000_000).meets_floor());
        assert!(space(u64::MAX, u64::MAX).meets_floor());
        assert!(!space(0, u64::MAX).meets_floor());
    }

    #[test]
    fn a_drive_without_a_size_is_not_measured() {
        assert!(!space(0, 0).meets_floor());
        assert!(!space(5, 0).meets_floor());
        assert_eq!(space(5, 0).free_percent(), 0);
    }

    #[test]
    fn floor_bytes_and_percent_round_as_shown() {
        assert_eq!(space(0, 100).floor_bytes(), 10);
        assert_eq!(space(0, 1_000).floor_bytes(), 100);
        assert_eq!(space(0, 1_005).floor_bytes(), 101);
        assert_eq!(space(9, 100).free_percent(), 9);
        assert_eq!(space(250, 1_000).free_percent(), 25);
        assert_eq!(space(2_000, 1_000).free_percent(), 100);
    }
}
