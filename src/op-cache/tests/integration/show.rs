//! `op-cache show` gives each fetch time to a person, in the zone of the reader.
//!
//! The cache file holds the time as RFC 3339 text in UTC. The test runs the real
//! binary on a cache file that it writes, thus it never reaches the 1Password
//! CLI.
#![cfg(unix)]

use std::fs;

use gitscratch::testing::TestRepo;

use crate::CACHE_FILENAME;

/// The zone of the reader, UTC-5 with no daylight saving time. The zone of the
/// machine must not change the text, and the zone is not UTC, thus a text in UTC
/// cannot pass.
const READER_ZONE: &str = "EST5";

#[test]
fn show_gives_the_fetch_time_in_the_zone_of_the_reader() {
    let fixture = TestRepo::init();
    let cache_path = fixture.path().join(CACHE_FILENAME);
    let cache = serde_json::json!({
        "op://Private/Item/field": {
            "value": "fake-secret-for-tests-only",
            "fetchedAt": "2026-07-01T17:30:05.123456789+00:00",
        },
    })
    .to_string();
    fs::write(&cache_path, &cache).expect("write the cache file");

    let output = childenv::fixture_command(env!("CARGO_BIN_EXE_op-cache"))
        .arg("show")
        .env("TZ", READER_ZONE)
        .current_dir(fixture.path())
        .output()
        .expect("run op-cache");

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "op-cache show failed\nstdout: {stdout}\nstderr: {stderr}"
    );
    assert_eq!(
        stdout,
        "  op://Private/Item/field  (fetched: 2026-07-01 12:30:05 PM)\n"
    );
    assert_eq!(
        fs::read_to_string(&cache_path).expect("read the cache file"),
        cache,
        "the cache file must keep its RFC 3339 text"
    );
}
