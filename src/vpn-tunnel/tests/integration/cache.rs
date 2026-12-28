//! The op-cache file of `vpn-tunnel`: one file for each user.

use crate::support::{files_that_hold, Fixture, KEY_1};

#[test]
fn the_cache_file_is_in_the_home_of_the_user_and_not_in_the_working_directory() {
    // The working directory is in no git repository, thus the test also
    // proves that the location of the cache does not come from git.
    let fixture = Fixture::new();

    fixture.run(&["generate", "--output-dir", "a"]).success();

    let in_home = files_that_hold(&fixture.home(), KEY_1);
    assert_eq!(
        in_home.len(),
        1,
        "one file of the user holds the key: {in_home:?}"
    );
    let cache = in_home.first().expect("the cache file");
    assert!(
        cache
            .parent()
            .is_some_and(|directory| directory.ends_with("vpn-tunnel")),
        "the cache is in the config directory of vpn-tunnel: {}",
        cache.display()
    );
    let mode = std::fs::metadata(cache)
        .expect("the cache file")
        .permissions();
    assert_eq!(
        std::os::unix::fs::PermissionsExt::mode(&mode) & 0o777,
        0o600,
        "only the user can read the cache"
    );
}
