//! The files that all tunnels of one user share.

use anyhow::{Context, Result};
use op_cache::OpCache;
use std::path::PathBuf;

/// The name of the directory of this tool in the config directory of the user.
const TOOL_DIRECTORY: &str = "vpn-tunnel";

/// The op-cache file. op-cache gives it mode 600.
const OP_CACHE_FILE: &str = ".op-cache.json";

/// The directory of `vpn-tunnel` in the config directory of the user:
/// `~/.config/vpn-tunnel` on Linux, and
/// `~/Library/Application Support/vpn-tunnel` on macOS.
///
/// The location does not depend on the working directory or on the tunnel
/// directory. Thus `generate` and `up` find the same cache, and a tunnel
/// starts from a directory that is in no git repository.
pub struct UserDirectory(PathBuf);

impl UserDirectory {
    /// Finds the directory. This function does not make it.
    ///
    /// # Errors
    ///
    /// Returns an error when the system names no config directory, which
    /// occurs when the user has no home directory.
    pub fn find() -> Result<Self> {
        let config = dirs::config_dir().context(
            "cannot find your config directory\nSet the variable HOME to your home directory, \
             then run the command again.",
        )?;
        Ok(Self(config.join(TOOL_DIRECTORY)))
    }

    /// The cache of the WireGuard credentials. op-cache makes the file and the
    /// directory on the first write.
    pub fn op_cache(&self) -> OpCache {
        OpCache::with_path(self.0.join(OP_CACHE_FILE))
    }
}
