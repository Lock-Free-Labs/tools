//! The files that all tunnels of one user share.

use anyhow::{Context, Result};
use op_cache::OpCache;
use std::fs::{self, File, TryLockError};
use std::path::PathBuf;

/// The name of the directory of this tool in the config directory of the user.
const TOOL_DIRECTORY: &str = "vpn-tunnel";

/// The op-cache file. op-cache gives it mode 600.
const OP_CACHE_FILE: &str = ".op-cache.json";

/// The lock file that every start of a tunnel holds. It stays after the start,
/// because a start that removes it lets two others lock two different files.
const START_LOCK_FILE: &str = "start.lock";

/// The directory of `vpn-tunnel` in the config directory of the user.
///
/// On Linux, it is `$XDG_CONFIG_HOME/vpn-tunnel`, with the default
/// `~/.config/vpn-tunnel`. On macOS, it is
/// `~/Library/Application Support/vpn-tunnel`.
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

    /// Waits until no other run of this user starts a tunnel, and gives the
    /// turn to this run. A drop of the [`StartTurn`] ends the turn.
    ///
    /// Docker reports the key of a tunnel only after its container runs. So a
    /// run holds its turn from the selection of a key until `docker compose up`
    /// returns, and the next run then sees that key. The system ends the turn of
    /// a process that stops, thus a crash blocks no other run.
    ///
    /// # Errors
    ///
    /// Returns an error when the lock file cannot be made or locked.
    pub fn start_turn(&self) -> Result<StartTurn> {
        let path = self.0.join(START_LOCK_FILE);
        let take = || -> std::io::Result<File> {
            fs::create_dir_all(&self.0)?;
            let file = File::options()
                .create(true)
                .truncate(false)
                .write(true)
                .open(&path)?;
            match file.try_lock() {
                Ok(()) => {}
                Err(TryLockError::WouldBlock) => {
                    eprintln!(
                        "A different vpn-tunnel run starts a tunnel now. This run waits for it."
                    );
                    file.lock()?;
                }
                Err(TryLockError::Error(error)) => return Err(error),
            }
            Ok(file)
        };
        let file = take().with_context(|| format!("cannot lock {}", path.display()))?;
        Ok(StartTurn(file))
    }
}

/// The turn of one run to start a tunnel. See [`UserDirectory::start_turn`].
#[must_use = "a drop of the turn ends it"]
pub struct StartTurn(File);

impl Drop for StartTurn {
    fn drop(&mut self) {
        // The close of the file ends the turn too. An error has no effect here.
        self.0.unlock().ok();
    }
}
