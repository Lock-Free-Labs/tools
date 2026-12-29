//! The op-cache file of `vpn-tunnel`: one file for each user.

use crate::support::{files_that_hold, Fixture, ITEM, KEY_1};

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

#[test]
fn generate_names_the_file_that_holds_the_keys() {
    let fixture = Fixture::new();

    let run = fixture.run(&["generate", "--output-dir", "a"]).success();

    let in_home = files_that_hold(&fixture.home(), KEY_1);
    let cache = in_home.first().expect("the cache file");
    assert!(
        run.stdout.lines().any(|line| {
            line == "No file in a holds a key. The tunnel gets a free one when it starts."
        }),
        "{run:?}"
    );
    assert!(
        run.stdout.contains(&cache.display().to_string()),
        "the output names {}: {run:?}",
        cache.display()
    );
    assert!(!run.stdout.contains("No file holds a key"), "{run:?}");
}

#[test]
fn invalidate_makes_the_next_run_read_1password_again() {
    let fixture = Fixture::new();
    let other = "op://Work/Other WireGuard key";
    fixture.item(other, &[("credential", "key-of-the-other-item")]);
    let generate = |path: &str| {
        fixture
            .run(&["generate", "--output-dir", "a", "--op-path", path])
            .success();
    };
    generate(ITEM);
    generate(other);
    generate(ITEM);
    generate(other);
    assert_eq!(fixture.op_calls().len(), 2, "{:?}", fixture.op_calls());

    let run = fixture.run(&["invalidate", "--op-path", other]).success();
    assert!(run.stdout.contains(other), "{run:?}");
    generate(ITEM);
    assert_eq!(
        fixture.op_calls().len(),
        2,
        "invalidate forgets only the item that it names: {:?}",
        fixture.op_calls()
    );
    generate(other);
    assert_eq!(fixture.op_calls().len(), 3, "{:?}", fixture.op_calls());

    fixture.run(&["invalidate"]).success();
    generate(ITEM);
    assert_eq!(
        fixture.op_calls().len(),
        4,
        "with no --op-path, invalidate forgets the default item: {:?}",
        fixture.op_calls()
    );
}

#[test]
fn invalidate_refuses_the_path_of_a_field() {
    // The cache holds the credentials under the path of the item, so a path of
    // a field forgets nothing.
    let fixture = Fixture::new();

    let run = fixture
        .run(&["invalidate", "--op-path", &format!("{ITEM}/credential")])
        .failure();

    assert!(run.stderr.contains("op://vault/item"), "{run:?}");
}
