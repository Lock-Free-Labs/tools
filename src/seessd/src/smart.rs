//! The values of the SMART / Health Information log page of an NVMe controller.
//!
//! This module gets the bytes of the log page and reads no device. The offsets are
//! those of the NVMe Base Specification, log identifier `0x02`. Each number is
//! little-endian:
//!
//! | Bytes | Value |
//! | --- | --- |
//! | 1 to 2 | the composite temperature, in kelvin |
//! | 3 | the available spare, in percent |
//! | 4 | the threshold of the available spare, in percent |
//! | 5 | the percentage used, which can be above 100 |
//! | 32 to 47 | the data units read |
//! | 48 to 63 | the data units written |

use std::io;
use std::path::{Path, PathBuf};

use shellquote::shell_quote;
use thiserror::Error;

use crate::disks::{self, Controller};

/// The command that shows the messages of the driver.
pub const DRIVER_MESSAGES: &str = "sudo dmesg";

/// The bytes of the log page.
pub const LOG_PAGE_LEN: usize = 512;

/// The bytes of one data unit: 1,000 blocks of 512 bytes. The unit does not change
/// with the sector size of the disk.
const BYTES_PER_DATA_UNIT: u128 = 512_000;

/// 0 °C in kelvin, as `smartctl` rounds it.
const ZERO_CELSIUS: i32 = 273;

/// The six values of the log page that `seessd` shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Health {
    /// The composite temperature, in °C.
    pub temperature: i32,
    /// The available spare, in percent.
    pub spare: u8,
    /// The disk reports a fault when the available spare is below this percentage.
    pub spare_threshold: u8,
    /// The part of the rated life that the disk used, in percent. It can be above 100.
    pub used: u8,
    /// The data that the host read.
    pub read: DataUnits,
    /// The data that the host wrote.
    pub written: DataUnits,
}

/// A count of data units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DataUnits(pub u128);

/// The reply of a disk is not a complete log page.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("the reply has {found} bytes, and the SMART log page has {LOG_PAGE_LEN}")]
pub struct TooShort {
    /// The bytes of the reply.
    found: usize,
}

/// A count of data units that has no count of bytes.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{0} data units are too many for a count of bytes")]
pub struct TooLarge(u128);

/// The reason why a disk gives no SMART values.
#[derive(Debug, Error)]
pub enum Fault {
    /// Only root can open the device file.
    #[error("SMART data needs root")]
    NeedsRoot,
    /// The device file does not open for a different reason.
    #[error("cannot open {}: {source}", device.display())]
    Open {
        /// The device file.
        device: PathBuf,
        /// The error of the system.
        source: io::Error,
    },
    /// The command for the log page failed.
    #[error("cannot read the log page of {}: {source}", device.display())]
    Command {
        /// The device file.
        device: PathBuf,
        /// The error of the system.
        source: io::Error,
    },
    /// The reply is not a complete log page.
    #[error("cannot use the log page of {}: {source}", device.display())]
    Page {
        /// The device file.
        device: PathBuf,
        /// The fault of the reply.
        source: TooShort,
    },
    /// The command for the log page of this reading has no answer yet.
    #[error("the disk does not answer the command for its log page")]
    NoAnswer {
        /// The values of an older command, whose answer came after the reading that
        /// asked for them.
        late: Option<Health>,
    },
}

impl Fault {
    /// The one command that a person runs next. `disks` holds each disk of the screen,
    /// because the command for root names each of them.
    ///
    /// The `match` has no `_` arm. Thus a new fault does not compile until it has its
    /// next step.
    pub fn command(&self, disks: &[Controller]) -> String {
        match self {
            Self::NeedsRoot => {
                format!("sudo \"$(command -v seessd)\" {}", disks::names(disks, " "))
            }
            Self::Open { device, .. } => {
                format!("ls -l {}", shell_quote(&device.to_string_lossy()))
            }
            Self::Command { .. } | Self::Page { .. } | Self::NoAnswer { .. } => {
                DRIVER_MESSAGES.to_owned()
            }
        }
    }
}

/// The values of the disk with the device file `device`.
///
/// `open` opens the device file, and `command` gets the bytes of the log page from it.
/// Both are parameters, thus a test reads no device.
///
/// # Errors
///
/// Returns [`Fault::NeedsRoot`] when `open` fails with a permission error, and a
/// different [`Fault`] for each other failure.
pub fn read<D>(
    device: &Path,
    open: impl FnOnce(&Path) -> io::Result<D>,
    command: impl FnOnce(&D) -> io::Result<Vec<u8>>,
) -> Result<Health, Fault> {
    let device = device.to_owned();
    let file = match open(&device) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            return Err(Fault::NeedsRoot);
        }
        Err(source) => return Err(Fault::Open { device, source }),
    };
    match command(&file) {
        Ok(log) => Health::parse(&log).map_err(|source| Fault::Page { device, source }),
        Err(source) => Err(Fault::Command { device, source }),
    }
}

impl Health {
    /// The values of `log`, the bytes of one log page.
    ///
    /// # Errors
    ///
    /// Returns [`TooShort`] when `log` has fewer than [`LOG_PAGE_LEN`] bytes.
    pub fn parse(log: &[u8]) -> Result<Self, TooShort> {
        log.get(..LOG_PAGE_LEN)
            .and_then(Self::of_complete)
            .ok_or(TooShort { found: log.len() })
    }

    /// The values of a complete log page, or `None` when a field is not in it.
    fn of_complete(log: &[u8]) -> Option<Self> {
        let byte = |offset| field(log, offset).map(u8::from_le_bytes);
        let units = |offset| field(log, offset).map(u128::from_le_bytes).map(DataUnits);
        Some(Self {
            temperature: i32::from(field(log, 1).map(u16::from_le_bytes)?) - ZERO_CELSIUS,
            spare: byte(3)?,
            spare_threshold: byte(4)?,
            used: byte(5)?,
            read: units(32)?,
            written: units(48)?,
        })
    }
}

/// The `N` bytes of `log` that start at `offset`.
fn field<const N: usize>(log: &[u8], offset: usize) -> Option<[u8; N]> {
    log.get(offset..)?.first_chunk().copied()
}

impl DataUnits {
    /// The bytes of the data units.
    ///
    /// # Errors
    ///
    /// Returns [`TooLarge`] when the product does not fit in 128 bits.
    pub fn bytes(self) -> Result<u128, TooLarge> {
        self.0
            .checked_mul(BYTES_PER_DATA_UNIT)
            .ok_or(TooLarge(self.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The device file of the disk of the tests of [`read`]. No test opens it.
    const DEVICE: &str = "/dev/nvme0";

    /// The text of the fault of a disk whose open gives `open` and whose command gives
    /// `command`.
    fn fault(open: io::Result<()>, command: io::Result<Vec<u8>>) -> String {
        read(Path::new(DEVICE), |_| open, |()| command)
            .expect_err("a fault")
            .to_string()
    }

    /// The error of the system with the number `errno`.
    fn system_error<T>(errno: i32) -> io::Result<T> {
        Err(io::Error::from_raw_os_error(errno))
    }

    #[test]
    fn a_disk_that_opens_and_answers_gives_its_values() {
        let mut opened = PathBuf::new();
        let health = read(
            Path::new(DEVICE),
            |device| {
                opened = device.to_owned();
                Ok("the open device")
            },
            |device| {
                assert_eq!(*device, "the open device");
                Ok(vec![0; LOG_PAGE_LEN])
            },
        )
        .expect("the values");
        assert_eq!(health.spare, 0);
        assert_eq!(opened, Path::new(DEVICE));
    }

    /// `EACCES` and `EPERM` are both a permission error.
    #[test]
    fn an_open_that_fails_with_a_permission_error_needs_root() {
        for errno in [13, 1] {
            assert_eq!(
                fault(system_error(errno), Ok(Vec::new())),
                "SMART data needs root"
            );
        }
    }

    #[test]
    fn each_other_failure_gives_the_error_of_the_system() {
        assert_eq!(
            fault(system_error(2), Ok(Vec::new())),
            "cannot open /dev/nvme0: No such file or directory (os error 2)"
        );
        assert_eq!(
            fault(Ok(()), system_error(5)),
            "cannot read the log page of /dev/nvme0: Input/output error (os error 5)"
        );
        assert_eq!(
            fault(Ok(()), system_error(13)),
            "cannot read the log page of /dev/nvme0: Permission denied (os error 13)"
        );
        assert_eq!(
            fault(Ok(()), Ok(vec![0; 511])),
            "cannot use the log page of /dev/nvme0: the reply has 511 bytes, and \
             the SMART log page has 512"
        );
    }

    #[test]
    fn a_disk_that_does_not_answer_has_its_text() {
        assert_eq!(
            Fault::NoAnswer { late: None }.to_string(),
            "the disk does not answer the command for its log page"
        );
    }

    #[test]
    fn each_fault_has_its_command() {
        let screen: Vec<Controller> = crate::fixture::disks(&[("nvme0", "A"), ("nvme1", "B")])
            .iter()
            .map(|disk| disk.controller)
            .collect();
        let device = || PathBuf::from(DEVICE);
        let failed = || io::Error::from_raw_os_error(5);
        for (fault, expected) in [
            (
                Fault::NeedsRoot,
                "sudo \"$(command -v seessd)\" nvme0 nvme1",
            ),
            (
                Fault::Open {
                    device: device(),
                    source: failed(),
                },
                "ls -l '/dev/nvme0'",
            ),
            (
                Fault::Command {
                    device: device(),
                    source: failed(),
                },
                "sudo dmesg",
            ),
            (
                Fault::Page {
                    device: device(),
                    source: TooShort { found: 1 },
                },
                "sudo dmesg",
            ),
            (Fault::NoAnswer { late: None }, "sudo dmesg"),
        ] {
            assert_eq!(fault.command(&screen), expected, "{fault}");
        }
    }

    /// The log page of one real disk, with what two sources say about it.
    struct Disk {
        /// The bytes that `smartctl -l nvmelog,0x02,0x200` gave.
        log: &'static [u8],
        /// The values that a person decoded from the same bytes.
        decoded: Health,
        /// The values of `smartctl --json`, 112 minutes before the log page.
        smartctl: &'static str,
    }

    /// The two disks of a real host.
    const DISKS: [Disk; 2] = [
        Disk {
            log: include_bytes!("../tests/fixtures/smart-log-nvme0.bin"),
            decoded: Health {
                temperature: 43,
                spare: 100,
                spare_threshold: 10,
                used: 3,
                read: DataUnits(188_751_535),
                written: DataUnits(204_796_126),
            },
            smartctl: include_str!("../tests/fixtures/smartctl-nvme0.json"),
        },
        Disk {
            log: include_bytes!("../tests/fixtures/smart-log-nvme1.bin"),
            decoded: Health {
                temperature: 50,
                spare: 100,
                spare_threshold: 10,
                used: 0,
                read: DataUnits(75_259_328),
                written: DataUnits(60_750_708),
            },
            smartctl: include_str!("../tests/fixtures/smartctl-nvme1.json"),
        },
    ];

    #[test]
    fn a_real_log_page_gives_the_six_values() {
        for disk in DISKS {
            assert_eq!(Health::parse(disk.log), Ok(disk.decoded));
        }
    }

    /// The log page is newer than the JSON, thus only the temperature and the two
    /// counters can differ. A counter never decreases, and it moved by 1.1% at most.
    #[test]
    fn a_real_log_page_agrees_with_smartctl() {
        for disk in DISKS {
            let health = Health::parse(disk.log).expect("a complete log page");
            let json: serde_json::Value = serde_json::from_str(disk.smartctl).expect("JSON");
            let value = |key: &str| {
                json.pointer(&format!("/nvme_smart_health_information_log/{key}"))
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or_else(|| panic!("no {key} in {json}"))
            };
            assert_eq!(u64::from(health.spare), value("available_spare"));
            assert_eq!(
                u64::from(health.spare_threshold),
                value("available_spare_threshold")
            );
            assert_eq!(u64::from(health.used), value("percentage_used"));

            let temperature = u64::try_from(health.temperature).expect("above 0 °C");
            assert!(temperature.abs_diff(value("temperature")) <= 1);

            for (units, key) in [
                (health.read, "data_units_read"),
                (health.written, "data_units_written"),
            ] {
                let earlier = u128::from(value(key));
                let most = earlier + earlier * 11 / 1000;
                assert!(
                    (earlier..=most).contains(&units.0),
                    "{key}: {} is not between {earlier} and {most}",
                    units.0
                );
            }
        }
    }

    /// Each field has a different value, thus a wrong offset or a wrong byte order
    /// gives a wrong value.
    #[test]
    fn each_field_is_at_its_offset_and_is_little_endian() {
        let mut log = [0xEE_u8; LOG_PAGE_LEN];
        let mut write = |offset: usize, bytes: &[u8]| {
            for (target, byte) in log.iter_mut().skip(offset).zip(bytes) {
                *target = *byte;
            }
        };
        let read = u128::MAX / 3;
        let written = u128::MAX / 5;
        write(1, &300_u16.to_le_bytes());
        write(3, &[91, 12, 255]);
        write(32, &read.to_le_bytes());
        write(48, &written.to_le_bytes());
        assert_eq!(
            Health::parse(&log),
            Ok(Health {
                temperature: 27,
                spare: 91,
                spare_threshold: 12,
                used: 255,
                read: DataUnits(read),
                written: DataUnits(written),
            })
        );
    }

    #[test]
    fn each_temperature_of_16_bits_has_a_value() {
        for (kelvin, celsius) in [(0_u16, -273), (273, 0), (u16::MAX, 65_262)] {
            let mut log = vec![0];
            log.extend(kelvin.to_le_bytes());
            log.resize(LOG_PAGE_LEN, 0);
            let health = Health::parse(&log).expect("a complete log page");
            assert_eq!(health.temperature, celsius);
        }
    }

    #[test]
    fn a_reply_that_is_too_short_is_an_error_at_each_length() {
        let log = [1_u8; LOG_PAGE_LEN];
        for length in 0..LOG_PAGE_LEN {
            let short = log.get(..length).expect("a part of the page");
            assert_eq!(Health::parse(short), Err(TooShort { found: length }));
        }
        assert!(Health::parse(&log).is_ok());
        assert_eq!(
            TooShort { found: 100 }.to_string(),
            "the reply has 100 bytes, and the SMART log page has 512"
        );
    }

    #[test]
    fn one_data_unit_is_512_000_bytes() {
        assert_eq!(DataUnits(0).bytes(), Ok(0));
        assert_eq!(DataUnits(1).bytes(), Ok(512_000));
        // The data units written of the first real disk.
        assert_eq!(DataUnits(204_796_126).bytes(), Ok(104_855_616_512_000));
    }

    #[test]
    fn a_count_that_does_not_fit_is_an_error() {
        let most = u128::MAX / 512_000;
        assert_eq!(DataUnits(most).bytes(), Ok(most * 512_000));
        assert_eq!(DataUnits(most + 1).bytes(), Err(TooLarge(most + 1)));
        assert_eq!(DataUnits(u128::MAX).bytes(), Err(TooLarge(u128::MAX)));
    }
}
