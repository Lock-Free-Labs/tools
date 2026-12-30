//! `dca` on a platform that is not Linux.

use crate::support::{dca, plain};

#[test]
fn dca_says_that_it_needs_linux() {
    for arguments in [
        &[][..],
        &["--format", "json"],
        &["--device", "disk0", "--interval", "250ms"],
    ] {
        let output = dca(arguments);
        assert_eq!(output.status.code(), Some(1), "{arguments:?}");
        assert_eq!(
            plain(&output.stderr),
            format!("dca needs Linux: it reads /proc and {}.\n", blockdev::PATH)
        );
        assert!(output.stdout.is_empty(), "{arguments:?}");
    }
}
