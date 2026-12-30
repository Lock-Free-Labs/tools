//! The NVMe disks of the host, and the choice of 1 to 3 of them.
//!
//! One disk is one NVMe controller, for example `nvme0`. Its counters are those of its
//! namespaces, for example `nvme0n1`.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use thiserror::Error;

/// The directory with one entry for each controller, relative to the root.
const CLASS: &str = "sys/class/nvme";

/// The file with the model name, in the directory of a controller.
const MODEL: &str = "model";

/// The start of the name of a controller.
const NAME: &str = "nvme";

/// The directory of the device files, relative to the root.
const DEVICE_FILES: &str = "dev";

/// The start of the path of a device file, as a person writes it.
const DEV: &str = "/dev/";

/// The most disks of one screen.
const MOST: usize = 3;

/// The model name of a controller that gives none.
const UNKNOWN_MODEL: &str = "unknown model";

/// The next step on a host with no NVMe disk.
pub const LIST_EACH_DISK: &str = "To see each disk of this host, run this command:\n\n    \
                                  lsblk --nodeps -o NAME,TRAN,MODEL";

/// One NVMe controller. Its text is its name, for example `nvme0`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Controller(u32);

/// The person picked no correct set of disks. Each message gives the fact, the disks
/// that exist, and a correct command.
#[derive(Debug, PartialEq, Eq, Error)]
pub enum Error {
    /// No controller has this name.
    #[error(
        "this host has no NVMe disk `{name}`\n\n{}",
        advice(existing, existing)
    )]
    Unknown {
        /// The name that the person gave.
        name: String,
        /// Each controller of the host.
        existing: Vec<Controller>,
    },
    /// The command names more than 3 disks.
    #[error(
        "seessd shows at most {MOST} disks, and this command names {}\n\n{}",
        picked.len(),
        advice(existing, picked)
    )]
    TooManyPicked {
        /// The disks that the command names.
        picked: Vec<Controller>,
        /// Each controller of the host.
        existing: Vec<Controller>,
    },
    /// The command names no disk, and the host has more than 3.
    #[error(
        "seessd shows at most {MOST} disks, and this host has {}\n\n{}",
        existing.len(),
        advice(existing, existing)
    )]
    TooManyExist {
        /// Each controller of the host.
        existing: Vec<Controller>,
    },
}

impl fmt::Display for Controller {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{NAME}{}", self.0)
    }
}

impl Controller {
    /// The controller with the name `name`, or `None` for a name of a different form.
    fn of_name(name: &str) -> Option<Self> {
        let digits = name.strip_prefix(NAME)?;
        let controller = Self(digits.parse().ok()?);
        // The number of a kernel name has no sign and no leading zero.
        (controller.to_string() == name).then_some(controller)
    }

    /// Tells if `text` names this controller: `nvme0`, `/dev/nvme0`, or the name of a
    /// namespace of this controller such as `nvme0n1`.
    ///
    /// The host must have the namespace in `devices`, its physical disks. With NVMe
    /// multipath, `devices` holds a path such as `nvme0c1n1`, and the name of its disk
    /// `nvme0n1` selects the controller of that path.
    fn has_name(self, text: &str, devices: &[String]) -> bool {
        let name = text.strip_prefix(DEV).unwrap_or(text);
        Self::of_name(name) == Some(self)
            || devices.iter().any(|device| {
                self.has_namespace(device)
                    && (device == name || blockdev::disk_of_path(device).as_deref() == Some(name))
            })
    }

    /// Tells if `disk` is the name of a namespace of this controller.
    fn has_namespace(self, disk: &str) -> bool {
        blockdev::nvme_controller(disk) == Some(self.0)
    }

    /// The device file of this controller below `root`.
    pub fn device_file(self, root: &Path) -> PathBuf {
        root.join(DEVICE_FILES).join(self.to_string())
    }

    /// The model name of this controller, from sysfs below `root`. A space takes the
    /// place of each control character.
    pub fn model(self, root: &Path) -> String {
        let file = directory(root).join(self.to_string()).join(MODEL);
        let text = fs::read_to_string(file)
            .unwrap_or_default()
            .replace(char::is_control, " ");
        match text.trim() {
            "" => UNKNOWN_MODEL.to_owned(),
            model => model.to_owned(),
        }
    }

    /// The namespaces of this controller, from `disks`, the physical disks of the host.
    pub fn namespaces(self, disks: &[String]) -> Vec<String> {
        disks
            .iter()
            .filter(|disk| self.has_namespace(disk))
            .cloned()
            .collect()
    }
}

/// The directory of the controllers of the host with the root directory `root`.
pub fn directory(root: &Path) -> PathBuf {
    root.join(CLASS)
}

/// Each controller of the host with the root directory `root`, in the order of their
/// numbers. A host with no NVMe driver has none.
///
/// # Errors
///
/// Returns the error of the system when the list cannot be read.
pub fn existing(root: &Path) -> io::Result<Vec<Controller>> {
    let entries = match fs::read_dir(directory(root)) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut controllers = Vec::new();
    for entry in entries {
        controllers.extend(entry?.file_name().to_str().and_then(Controller::of_name));
    }
    controllers.sort_unstable();
    Ok(controllers)
}

/// The disks that `picked` names, each one time, in the order of `picked`. If `picked`
/// is empty, each disk of `existing`. A name of a namespace selects a disk only when
/// `devices`, the physical disks of the host, has that namespace. If two controllers
/// have a path to it, the first one of `existing` wins.
///
/// # Errors
///
/// Returns an [`enum@Error`] when a name is unknown, and when the result has more than 3
/// disks.
pub fn select(
    existing: &[Controller],
    devices: &[String],
    picked: &[String],
) -> Result<Vec<Controller>, Error> {
    if picked.is_empty() {
        return if existing.len() > MOST {
            Err(Error::TooManyExist {
                existing: existing.to_vec(),
            })
        } else {
            Ok(existing.to_vec())
        };
    }
    let mut selected = Vec::new();
    for name in picked {
        let Some(&controller) = existing.iter().find(|disk| disk.has_name(name, devices)) else {
            return Err(Error::Unknown {
                name: name.clone(),
                existing: existing.to_vec(),
            });
        };
        if !selected.contains(&controller) {
            selected.push(controller);
        }
    }
    if selected.len() > MOST {
        return Err(Error::TooManyPicked {
            picked: selected,
            existing: existing.to_vec(),
        });
    }
    Ok(selected)
}

/// The disks that exist, and a command that shows the first ones of `command`.
fn advice(existing: &[Controller], command: &[Controller]) -> String {
    if existing.is_empty() {
        return format!(
            "No NVMe disk exists, and seessd shows only NVMe disks.\n\n{LIST_EACH_DISK}"
        );
    }
    let command = command.get(..MOST).unwrap_or(command);
    format!(
        "These disks exist: {}\nRun: seessd {}",
        names(existing, ", "),
        names(command, " ")
    )
}

/// The names of `disks`, with `separator` between them.
pub fn names(disks: &[Controller], separator: &str) -> String {
    disks
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(separator)
}

#[cfg(test)]
mod tests {
    use blockdev::testing::Tree;

    use super::*;

    /// A tree with the controllers `numbers`.
    fn host(numbers: &[u32]) -> Tree {
        let tree = Tree::new();
        for number in numbers {
            tree.write(&format!("{CLASS}/nvme{number}/{MODEL}"), "A model    \n");
        }
        tree
    }

    /// The names that a test picks on the command line.
    fn picked(names: &[&str]) -> Vec<String> {
        names.iter().map(ToString::to_string).collect()
    }

    /// The disks that `names` selects on a host with the controllers `numbers`, where
    /// each controller has the device of its namespace 1.
    fn selected(numbers: &[u32], names: &[&str]) -> Result<Vec<Controller>, Error> {
        let devices: Vec<String> = numbers
            .iter()
            .map(|number| format!("nvme{number}n1"))
            .collect();
        let devices: Vec<&str> = devices.iter().map(String::as_str).collect();
        selected_from(numbers, &devices, names)
    }

    /// The disks that `names` selects on a host with the controllers `numbers` and the
    /// block devices `devices`.
    fn selected_from(
        numbers: &[u32],
        devices: &[&str],
        names: &[&str],
    ) -> Result<Vec<Controller>, Error> {
        let existing = existing(host(numbers).root()).expect("the list of the controllers");
        select(&existing, &picked(devices), &picked(names))
    }

    /// The text of the error of the same choice.
    fn message(numbers: &[u32], names: &[&str]) -> String {
        selected(numbers, names)
            .expect_err("a usage error")
            .to_string()
    }

    #[test]
    fn the_three_names_of_a_disk_select_the_same_controller() {
        for name in ["nvme1", "/dev/nvme1", "nvme1n1", "/dev/nvme1n1", "nvme1n2"] {
            assert_eq!(
                selected_from(&[0, 1], &["nvme0n1", "nvme1n1", "nvme1n2"], &[name]),
                Ok(vec![Controller(1)]),
                "{name}"
            );
        }
    }

    #[test]
    fn no_argument_selects_each_controller_in_the_order_of_the_numbers() {
        assert_eq!(selected(&[0], &[]), Ok(vec![Controller(0)]));
        assert_eq!(
            selected(&[10, 2, 0], &[]),
            Ok(vec![Controller(0), Controller(2), Controller(10)])
        );
    }

    #[test]
    fn the_order_is_that_of_the_arguments_and_a_disk_counts_one_time() {
        assert_eq!(
            selected(
                &[0, 1, 2],
                &["nvme2", "nvme0", "nvme2n1", "/dev/nvme0", "nvme1"]
            ),
            Ok(vec![Controller(2), Controller(0), Controller(1)])
        );
    }

    #[test]
    fn an_unknown_name_lists_the_disks_and_gives_a_command() {
        for name in [
            "nvme7",
            "nvme",
            "nvme0n1p1",
            "nvme0n99",
            "nvme00n1",
            "/dev/nvme1n7",
            "nvme0c1n1",
            "nvme00",
            "nvme+0",
            "sda",
            "/dev/",
            "nvme日",
            "",
        ] {
            assert_eq!(
                message(&[0, 1], &["nvme0", name]),
                format!(
                    "this host has no NVMe disk `{name}`\n\nThese disks exist: nvme0, nvme1\n\
                     Run: seessd nvme0 nvme1"
                )
            );
        }
    }

    /// With NVMe multipath, the host has the path `nvme0c1n1` of controller 1, and
    /// `lsblk` shows its disk `nvme0n1`. The first number of the disk is that of the
    /// subsystem, and not that of a controller.
    #[test]
    fn the_name_of_a_multipath_disk_selects_the_controller_of_its_path() {
        for name in ["nvme0n1", "nvme0c1n1", "/dev/nvme0n1"] {
            assert_eq!(
                selected_from(&[0, 1], &["nvme0c1n1"], &[name]),
                Ok(vec![Controller(1)]),
                "{name}"
            );
        }
    }

    /// A correct command names 3 disks at most.
    #[test]
    fn a_fourth_disk_lists_the_disks_and_gives_a_command() {
        let all = ["nvme4", "nvme1", "nvme2", "nvme3"];
        assert_eq!(
            message(&[0, 1, 2, 3, 4], &all),
            "seessd shows at most 3 disks, and this command names 4\n\n\
             These disks exist: nvme0, nvme1, nvme2, nvme3, nvme4\nRun: seessd nvme4 nvme1 nvme2"
        );
        assert_eq!(
            message(&[0, 1, 2, 3, 4], &[]),
            "seessd shows at most 3 disks, and this host has 5\n\n\
             These disks exist: nvme0, nvme1, nvme2, nvme3, nvme4\nRun: seessd nvme0 nvme1 nvme2"
        );
        assert_eq!(
            message(&[0, 1, 2, 3, 4], &["sda"]),
            "this host has no NVMe disk `sda`\n\n\
             These disks exist: nvme0, nvme1, nvme2, nvme3, nvme4\nRun: seessd nvme0 nvme1 nvme2"
        );
    }

    #[test]
    fn a_name_on_a_host_with_no_nvme_disk_gives_the_command_that_lists_each_disk() {
        assert_eq!(
            message(&[], &["nvme0"]),
            "this host has no NVMe disk `nvme0`\n\nNo NVMe disk exists, and seessd shows only \
             NVMe disks.\n\nTo see each disk of this host, run this command:\n\n    \
             lsblk --nodeps -o NAME,TRAN,MODEL"
        );
    }

    #[test]
    fn a_host_with_no_nvme_driver_has_no_disk() {
        assert_eq!(existing(Tree::new().root()).expect("no error"), []);
        assert_eq!(selected(&[], &[]), Ok(Vec::new()));
    }

    #[test]
    fn an_entry_that_is_not_a_controller_is_no_disk() {
        let tree = host(&[0]);
        for name in [
            "nvme-fabrics",
            "nvme",
            "nvme0n1",
            "nvme01",
            "nvme99999999999",
        ] {
            tree.write(&format!("{CLASS}/{name}/{MODEL}"), "x\n");
        }
        assert_eq!(existing(tree.root()).expect("a list"), [Controller(0)]);
    }

    #[test]
    fn the_model_has_no_padding() {
        let tree = host(&[0]);
        let model = format!("{CLASS}/nvme0/{MODEL}");
        tree.write(&model, "Samsung SSD 990 PRO 4TB                 \n");
        assert_eq!(Controller(0).model(tree.root()), "Samsung SSD 990 PRO 4TB");
        for text in ["", "   \n"] {
            tree.write(&model, text);
            assert_eq!(Controller(0).model(tree.root()), UNKNOWN_MODEL);
        }
        assert_eq!(Controller(1).model(tree.root()), UNKNOWN_MODEL);
    }

    /// The name comes from the firmware of the disk. A control character in it acts on
    /// the terminal.
    #[test]
    fn the_model_has_no_control_character() {
        let tree = host(&[0]);
        let model = format!("{CLASS}/nvme0/{MODEL}");
        tree.write(&model, "\x1b[2JA\rfast\nSSD\u{9b}4TB \x07\n");
        assert_eq!(Controller(0).model(tree.root()), "[2JA fast SSD 4TB");
        tree.write(&model, "\x1b\r\n");
        assert_eq!(Controller(0).model(tree.root()), UNKNOWN_MODEL);
    }

    #[test]
    fn the_device_file_is_below_the_root() {
        assert_eq!(
            Controller(3).device_file(Path::new("/")),
            Path::new("/dev/nvme3")
        );
        assert_eq!(
            Controller(3).device_file(Path::new("/tmp/tree")),
            Path::new("/tmp/tree/dev/nvme3")
        );
    }

    #[test]
    fn the_namespaces_are_those_of_the_controller() {
        let disks = picked(&["nvme0n1", "nvme0n2", "nvme10n1", "nvme5c1n1", "sda"]);
        assert_eq!(Controller(0).namespaces(&disks), ["nvme0n1", "nvme0n2"]);
        assert_eq!(Controller(1).namespaces(&disks), ["nvme5c1n1"]);
        assert_eq!(Controller(10).namespaces(&disks), ["nvme10n1"]);
        assert_eq!(Controller(2).namespaces(&disks), [""; 0]);
    }
}
