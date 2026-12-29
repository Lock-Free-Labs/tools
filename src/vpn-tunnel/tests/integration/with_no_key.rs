//! The commands that do not start a tunnel work with no key in the environment.

use crate::support::Fixture;

#[test]
fn the_other_commands_need_no_key_and_no_1password() {
    let fixture = Fixture::new();
    let tunnel = fixture.generate("a");
    fixture.run(&["up", "--dir", "a"]).success();
    let items_read = fixture.op_calls().len();
    let calls_before = fixture.docker_calls().len();

    let mut runs = Vec::new();
    for script in ["logs.sh", "status.sh", "stop.sh"] {
        runs.push((script, fixture.run_script(&tunnel.join(script)).success()));
    }
    fixture.run(&["up", "--dir", "a"]).success();
    for command in ["logs", "status", "down"] {
        runs.push((command, fixture.run(&[command, "--dir", "a"]).success()));
    }

    for (name, run) in &runs {
        assert_eq!(run.stderr, "", "{name}: {run:?}");
    }
    let with_a_key: Vec<_> = fixture
        .docker_calls()
        .into_iter()
        .skip(calls_before)
        .filter(|call| call.key.is_some())
        .map(|call| call.args)
        .collect();
    assert_eq!(
        with_a_key,
        [["compose", "up", "-d"]],
        "only a start gives a key to docker"
    );
    assert_eq!(fixture.op_calls().len(), items_read);
}
