//! The one `ioctl` of `seessd`: the NVMe admin command that reads the SMART log page.
//!
//! The module gives back the bytes of the log page and nothing more. `smart` gives
//! them a meaning. No test calls [`smart_log_page`], because a test must not send a
//! command to a disk.

use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;

use crate::smart::LOG_PAGE_LEN;

/// The opcode of the admin command Get Log Page.
const GET_LOG_PAGE: u8 = 0x02;

/// The identifier of the SMART / Health Information log page.
const SMART_LOG: u32 = 0x02;

/// The bytes of the log page, in the type of the command.
const PAGE_BYTES: u32 = 512;
const _: () = assert!(PAGE_BYTES as usize == LOG_PAGE_LEN);

/// The 32-bit words of the log page. The command holds this count minus 1.
const WORDS: u32 = PAGE_BYTES / 4;

/// The namespace identifier for the values of the whole controller.
const EACH_NAMESPACE: u32 = 0xffff_ffff;

/// The type of each request to the NVMe driver.
const REQUEST_TYPE: u8 = b'N';

/// The number of the request for an admin command. `0x43` is an I/O command.
const ADMIN_REQUEST: u8 = 0x41;

/// `struct nvme_passthru_cmd` of `linux/nvme_ioctl.h`, which is also
/// `struct nvme_admin_cmd`.
#[repr(C)]
#[derive(Debug, Default)]
struct AdminCommand {
    opcode: u8,
    flags: u8,
    rsvd1: u16,
    nsid: u32,
    cdw2: u32,
    cdw3: u32,
    metadata: u64,
    addr: u64,
    metadata_len: u32,
    data_len: u32,
    cdw10: u32,
    cdw11: u32,
    cdw12: u32,
    cdw13: u32,
    cdw14: u32,
    cdw15: u32,
    /// The time limit. With 0, the driver uses its own limit. The driver resets a
    /// controller that is too slow, thus a short limit here can stop the disk.
    timeout_ms: u32,
    result: u32,
}

nix::ioctl_readwrite!(
    /// `NVME_IOCTL_ADMIN_CMD` of `linux/nvme_ioctl.h`.
    #[expect(
        clippy::disallowed_methods,
        reason = "the ban is for the size of a terminal, and this request goes to a disk"
    )]
    nvme_admin_command,
    REQUEST_TYPE,
    ADMIN_REQUEST,
    AdminCommand
);

/// The bytes of the SMART log page of the NVMe controller with the open device file
/// `device`.
///
/// # Errors
///
/// Returns the error of the system, or the NVMe status of a command that the controller
/// refused.
#[expect(
    unsafe_code,
    reason = "the standard library has no ioctl, and the page has no other source"
)]
pub fn smart_log_page(device: &File) -> io::Result<[u8; LOG_PAGE_LEN]> {
    let mut page = [0; LOG_PAGE_LEN];
    let mut command = get_smart_log(&mut page);
    // SAFETY: `command` has the layout of the kernel, and it lives longer than the call.
    // The kernel writes at most `data_len` bytes at `addr`. These two fields come from
    // `page`, which also lives longer than the call, and which nothing else uses in it.
    // `metadata_len` is 0, thus the kernel uses no other address. A file that is no NVMe
    // controller refuses the request.
    let status = unsafe { nvme_admin_command(device.as_raw_fd(), &mut command) }?;
    accepted(status)?;
    Ok(page)
}

/// The command that puts the SMART log page into `page`.
fn get_smart_log(page: &mut [u8; LOG_PAGE_LEN]) -> AdminCommand {
    AdminCommand {
        opcode: GET_LOG_PAGE,
        nsid: EACH_NAMESPACE,
        addr: page.as_mut_ptr() as u64,
        data_len: PAGE_BYTES,
        cdw10: (WORDS - 1) << 16 | SMART_LOG,
        ..AdminCommand::default()
    }
}

/// Refuses each NVMe status but 0, which is a success.
///
/// The return value of the `ioctl` holds that status. It is above 0 when the controller
/// refused the command, and the page then holds no data.
fn accepted(status: i32) -> io::Result<()> {
    if status == 0 {
        return Ok(());
    }
    Err(io::Error::other(format!(
        "the controller refused the command with the NVMe status {status:#x}"
    )))
}

#[cfg(test)]
mod tests {
    use std::mem::{offset_of, size_of};

    use super::*;

    /// The size is a part of the number of the request. `NVME_IOCTL_ADMIN_CMD` is
    /// `_IOWR('N', 0x41, struct nvme_admin_cmd)`, which is `0xC0484E41`.
    #[test]
    fn the_request_is_that_of_the_kernel() {
        assert_eq!(
            nix::request_code_readwrite!(REQUEST_TYPE, ADMIN_REQUEST, size_of::<AdminCommand>()),
            0xC048_4E41
        );
    }

    /// The offsets of `struct nvme_passthru_cmd` that the command uses.
    #[test]
    fn the_command_has_the_layout_of_the_kernel() {
        assert_eq!(offset_of!(AdminCommand, nsid), 4);
        assert_eq!(offset_of!(AdminCommand, metadata), 16);
        assert_eq!(offset_of!(AdminCommand, addr), 24);
        assert_eq!(offset_of!(AdminCommand, metadata_len), 32);
        assert_eq!(offset_of!(AdminCommand, data_len), 36);
        assert_eq!(offset_of!(AdminCommand, cdw10), 40);
        assert_eq!(offset_of!(AdminCommand, timeout_ms), 64);
        assert_eq!(offset_of!(AdminCommand, result), 68);
        assert_eq!(size_of::<AdminCommand>(), 72);
    }

    /// Bits 16 to 31 of `cdw10` hold the count of the 32-bit words of the page, minus 1:
    /// 512 bytes are 128 words. Bits 0 to 7 hold the identifier of the log.
    #[test]
    fn the_command_asks_for_the_512_bytes_of_the_smart_log() {
        let mut page = [0; LOG_PAGE_LEN];
        let address = page.as_mut_ptr() as u64;
        let command = get_smart_log(&mut page);
        assert_eq!(command.opcode, 0x02);
        assert_eq!(command.nsid, u32::MAX);
        assert_eq!(command.addr, address);
        assert_eq!(command.data_len, 512);
        assert_eq!(command.cdw10, 0x007F_0002);
        assert_eq!(command.metadata_len, 0);
        assert_eq!(command.timeout_ms, 0);
    }

    #[test]
    fn a_status_of_the_controller_is_an_error() {
        assert!(accepted(0).is_ok());
        let error = accepted(0x4002).expect_err("a refusal");
        assert_eq!(
            error.to_string(),
            "the controller refused the command with the NVMe status 0x4002"
        );
    }
}
