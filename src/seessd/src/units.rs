//! A count of bytes for a person: the exact count, and a scaled value.
//!
//! A scaled value drops the digits after its last decimal, and it does not round up.
//! Thus it never shows more data than the disk moved, and 1,023.999 MiB does not
//! become 1,024.00 MiB.

use clap::ValueEnum;
use num_format::{Locale, ToFormattedString};

/// The decimals of a scaled size.
const SIZE_DECIMALS: u32 = 2;

/// The decimals of a scaled rate.
const RATE_DECIMALS: u32 = 1;

/// The units of a scaled value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Units {
    /// KiB, MiB, GiB, and TiB: each unit is 1,024 of the unit before it.
    Iec,
    /// kB, MB, GB, and TB: each unit is 1,000 of the unit before it. `smartctl` and
    /// the TBW rating of a disk use these units.
    Si,
}

impl Units {
    /// The size of a unit in the unit before it, and the names of the units above 1
    /// byte.
    fn scale(self) -> (u128, [&'static str; 6]) {
        match self {
            Self::Iec => (1024, ["KiB", "MiB", "GiB", "TiB", "PiB", "EiB"]),
            Self::Si => (1000, ["kB", "MB", "GB", "TB", "PB", "EB"]),
        }
    }

    /// `bytes` with 2 decimals at each magnitude, for example `105.37 TiB`. A count
    /// below the first unit is a whole count of bytes, for example `512 B`.
    pub fn size(self, bytes: u128) -> String {
        self.scaled(bytes, SIZE_DECIMALS)
    }

    /// The rate of `bytes_per_second` with 1 decimal, for example `312.4 MiB/s`.
    pub fn rate(self, bytes_per_second: u64) -> String {
        format!(
            "{}/s",
            self.scaled(u128::from(bytes_per_second), RATE_DECIMALS)
        )
    }

    /// `bytes` in the largest unit that gives a value of 1 or more.
    fn scaled(self, bytes: u128, decimals: u32) -> String {
        let (step, names) = self.scale();
        let mut unit = 1;
        let mut name = None;
        for next in names {
            if bytes / unit < step {
                break;
            }
            unit *= step;
            name = Some(next);
        }
        let Some(name) = name else {
            return format!("{bytes} B");
        };
        // The rest is less than the unit, which is 2^60 at most, thus the product fits.
        let parts = bytes % unit * 10_u128.pow(decimals) / unit;
        let places = decimals as usize;
        format!("{}.{parts:0places$} {name}", bytes / unit)
    }
}

/// Each digit of `bytes`, in groups of three, for example `95,132,873,178,112 B`.
pub fn exact(bytes: u128) -> String {
    format!("{} B", bytes.to_formatted_string(&Locale::en))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::smart::DataUnits;

    /// The bytes of 1 GiB, of 1 TiB, and of 1 PiB.
    const GIB: u128 = 1 << 30;
    const TIB: u128 = 1 << 40;
    const PIB: u128 = 1 << 50;

    /// Each pair of a count and its text in `units`.
    fn assert_sizes(units: Units, sizes: &[(u128, &str)]) {
        for (bytes, text) in sizes {
            assert_eq!(units.size(*bytes), *text, "{bytes} in {units:?}");
        }
    }

    #[test]
    fn an_exact_count_has_groups_of_three_digits() {
        for (bytes, text) in [
            (0, "0 B"),
            (999, "999 B"),
            (512_000, "512,000 B"),
            (95_132_873_178_112, "95,132,873,178,112 B"),
        ] {
            assert_eq!(exact(bytes), text);
        }
    }

    #[test]
    fn a_total_above_100_tib_keeps_2_decimals() {
        assert_sizes(
            Units::Iec,
            &[
                (105 * TIB + TIB * 37 / 100 + 1, "105.37 TiB"),
                (1023 * TIB + TIB * 99 / 100 + 1, "1023.99 TiB"),
                (PIB + PIB * 2 / 100 + 1, "1.02 PiB"),
            ],
        );
        assert_sizes(
            Units::Si,
            &[
                (105_370_000_000_000, "105.37 TB"),
                (999_990_000_000_000, "999.99 TB"),
                (1_020_000_000_000_000, "1.02 PB"),
            ],
        );
    }

    /// The data that the first real disk wrote, in the texts of issue #1093.
    #[test]
    fn the_data_units_of_a_real_disk_have_a_text_in_each_unit() {
        let bytes = DataUnits(204_796_126).bytes().expect("the count fits");
        assert_eq!(exact(bytes), "104,855,616,512,000 B");
        assert_eq!(Units::Iec.size(bytes), "95.36 TiB");
        assert_eq!(Units::Si.size(bytes), "104.85 TB");
    }

    #[test]
    fn each_magnitude_has_its_unit() {
        assert_sizes(
            Units::Iec,
            &[
                (0, "0 B"),
                (1023, "1023 B"),
                (1024, "1.00 KiB"),
                (1536, "1.50 KiB"),
                (1 << 20, "1.00 MiB"),
                (GIB, "1.00 GiB"),
                (TIB, "1.00 TiB"),
                (PIB, "1.00 PiB"),
                (1 << 60, "1.00 EiB"),
                (1 << 70, "1024.00 EiB"),
            ],
        );
        assert_sizes(
            Units::Si,
            &[
                (999, "999 B"),
                (1000, "1.00 kB"),
                (1_000_000, "1.00 MB"),
                (1_000_000_000, "1.00 GB"),
                (1_000_000_000_000, "1.00 TB"),
                (1_000_000_000_000_000, "1.00 PB"),
                (1_000_000_000_000_000_000, "1.00 EB"),
            ],
        );
    }

    #[test]
    fn a_scaled_value_never_rounds_up_to_the_next_unit() {
        assert_sizes(
            Units::Iec,
            &[
                ((1 << 20) - 1, "1023.99 KiB"),
                (GIB - 1, "1023.99 MiB"),
                (TIB - 1, "1023.99 GiB"),
            ],
        );
        assert_sizes(Units::Si, &[(999_999_999, "999.99 MB")]);
    }

    #[test]
    fn a_rate_has_1_decimal() {
        for (units, rate, text) in [
            (Units::Iec, 0, "0 B/s"),
            (Units::Iec, 327_680_000, "312.5 MiB/s"),
            (Units::Iec, 3_250_586, "3.1 MiB/s"),
            (Units::Si, 312_499_999, "312.4 MB/s"),
        ] {
            assert_eq!(units.rate(rate), text);
        }
    }

    #[test]
    fn the_largest_counts_cause_no_panic() {
        for units in [Units::Iec, Units::Si] {
            assert!(units.size(u128::MAX).contains(" E"), "{units:?}");
            assert!(units.rate(u64::MAX).contains(" E"), "{units:?}");
        }
        assert!(exact(u128::MAX).starts_with("340,282,366,920,938,463,"));
    }
}
