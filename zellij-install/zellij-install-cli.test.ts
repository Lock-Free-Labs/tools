// End-to-end tests of the zellij-install command. Each test runs the real
// script and the real git on a throwaway checkout. `cargo`, `ps` and `lsof` are
// fakes, so no test builds zellij or reads the processes of this machine.
//
//   node --test zellij-install/
//
// The Rust test in src/repo-guards/tests/integration/zellij_install.rs starts
// these tests, thus the pre-push hook and CI run them. The pre-commit hook also
// starts that test for a commit that stages a file of zellij-install.

import { describe, it, type TestContext } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import {
  chmodSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  realpathSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const SCRIPT = fileURLToPath(new URL("./zellij-install.ts", import.meta.url));

/** Catches a hang and nothing else. A run of the tool takes less than 1 s. */
const HANG_LIMIT_MS = 120_000;

const REMOTE = "upstream";
const BRANCH = "main";
const OLD_TAG = "v0.4.1";
const TRACKED_FILE = "tracked.txt";
const BUILD_CONTENT = "a build with no process-table scan";
const PREVIOUS_CONTENT = "the zellij that was installed before";

interface Outcome {
  readonly status: number | null;
  readonly stdout: string;
  readonly stderr: string;
}

interface Fixture {
  /** The checkout that the tool resets. Its HEAD is one commit behind upstream. */
  readonly repo: string;
  /** The install destination. It holds PREVIOUS_CONTENT at the start. */
  readonly dest: string;
  /** The destination that the tool takes from HOME when no `--dest` is given. */
  readonly defaultDest: string;
  /** The commit at the tip of the branch of the upstream repository. */
  readonly upstreamTip: string;
  /** Runs git in the checkout, and gives its standard output. */
  readonly git: (...args: string[]) => string;
  /** Adds a commit that changes TRACKED_FILE, and gives its hash. */
  readonly commit: (content: string) => string;
  /** Puts a fake command in front of the real one on the PATH of the tool. */
  readonly fake: (name: string, script: string) => void;
  /** Takes a command off the PATH of the tool, which then holds the other fakes only. */
  readonly uninstall: (name: string) => void;
  /** Runs the tool with exactly these arguments. */
  readonly runRaw: (...args: string[]) => Outcome;
  /** Runs the tool on the checkout and the destination of the fixture. */
  readonly run: (...args: string[]) => Outcome;
}

/** Runs a program to its end, and fails the test if the program does not succeed. */
function succeed(program: string, args: readonly string[], cwd: string, env: NodeJS.ProcessEnv): string {
  const result = spawnSync(program, args, { cwd, env, encoding: "utf8", timeout: HANG_LIMIT_MS });
  assert.equal(result.status, 0, `${program} ${args.join(" ")} failed: ${result.stderr}`);
  return result.stdout.trim();
}

/** Writes a file, and makes each directory above it. */
function plant(path: string, content: string): void {
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, content);
}

function makeFixture(t: TestContext): Fixture {
  // realpath, because the temporary directory of macOS is behind a symlink and
  // git prints the resolved path.
  const root = realpathSync(mkdtempSync(join(tmpdir(), `zellij-install-cli-${process.pid}-`)));
  t.after(() => rmSync(root, { recursive: true, force: true }));

  const bin = join(root, "bin");
  const home = join(root, "home");
  const upstream = join(root, "upstream");
  const repo = join(root, "repo");
  const dest = join(root, "installed", "zellij");
  const defaultDest = join(home, ".local", "bin", "zellij");
  mkdirSync(bin);
  mkdirSync(upstream);
  plant(dest, PREVIOUS_CONTENT);
  plant(defaultDest, PREVIOUS_CONTENT);

  // The environment holds these names only. Thus no GIT_ variable of a hook can
  // point a git child at a real repository.
  const env: NodeJS.ProcessEnv = {
    PATH: `${bin}:${process.env.PATH ?? ""}`,
    HOME: home,
    GIT_CONFIG_GLOBAL: "/dev/null",
    GIT_CONFIG_NOSYSTEM: "1",
  };

  const gitIn = (cwd: string, ...args: string[]): string =>
    succeed("git", ["-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid", ...args], cwd, env);
  const commitIn = (cwd: string, content: string): string => {
    writeFileSync(join(cwd, TRACKED_FILE), content);
    gitIn(cwd, "add", "--all");
    gitIn(cwd, "commit", "--quiet", "--message", content);
    return gitIn(cwd, "rev-parse", "HEAD");
  };

  // The tool gives git the words `<ref>` and `<ref>..HEAD`. Each word has a file
  // that matches it, so a shell expands a glob in the ref at both places.
  gitIn(upstream, "init", "--quiet", "--initial-branch", BRANCH);
  assert.equal(gitIn(upstream, "rev-parse", "--show-toplevel"), upstream);
  writeFileSync(join(upstream, OLD_TAG), "");
  writeFileSync(join(upstream, `${OLD_TAG}..HEAD`), "");
  commitIn(upstream, "first");
  gitIn(upstream, "tag", OLD_TAG);
  commitIn(upstream, "second");
  gitIn(root, "clone", "--quiet", "--origin", REMOTE, upstream, repo);
  assert.equal(gitIn(repo, "rev-parse", "--show-toplevel"), repo);
  const upstreamTip = commitIn(upstream, "third");

  const fake = (name: string, script: string): void => {
    const path = join(bin, name);
    writeFileSync(path, `#!/bin/sh\n${script}\n`);
    chmodSync(path, 0o755);
  };
  fake("cargo", `mkdir -p target/release && printf '%s' '${BUILD_CONTENT}' > target/release/zellij`);
  fake("ps", "exit 0");
  fake("lsof", "exit 1");

  let toolPath = env.PATH;
  const uninstall = (name: string): void => {
    rmSync(join(bin, name), { force: true });
    toolPath = bin;
  };
  const runRaw = (...args: string[]): Outcome => {
    const { status, stdout, stderr } = spawnSync(process.execPath, [SCRIPT, ...args], {
      cwd: root,
      env: { ...env, PATH: toolPath },
      encoding: "utf8",
      timeout: HANG_LIMIT_MS,
    });
    return { status, stdout, stderr };
  };

  return {
    repo,
    dest,
    defaultDest,
    upstreamTip,
    git: (...args) => gitIn(repo, ...args),
    commit: (content) => commitIn(repo, content),
    fake,
    uninstall,
    runRaw,
    run: (...args) => runRaw("--repo", repo, "--dest", dest, ...args),
  };
}

/** Everything that a refused run must not change. */
function snapshot({ repo, dest, defaultDest, git }: Fixture): unknown {
  return {
    head: git("rev-parse", "HEAD"),
    files: readdirSync(repo).sort(),
    tracked: readFileSync(join(repo, TRACKED_FILE), "utf8"),
    installed: readFileSync(dest, "utf8"),
    installedByDefault: readFileSync(defaultDest, "utf8"),
  };
}

/** Runs the tool, and proves that it refused and changed nothing. */
function assertRefused(fixture: Fixture, run: () => Outcome): Outcome {
  const before = snapshot(fixture);
  const outcome = run();
  assert.equal(outcome.status, 1, outcome.stderr);
  assert.deepEqual(snapshot(fixture), before, outcome.stderr);
  return outcome;
}

describe("a run that the tool permits", () => {
  it("fetches, resets to the ref, builds, and installs", (t) => {
    const fixture = makeFixture(t);
    const outcome = fixture.run();
    assert.equal(outcome.status, 0, outcome.stderr);
    assert.equal(fixture.git("rev-parse", "HEAD"), fixture.upstreamTip);
    assert.equal(readFileSync(fixture.dest, "utf8"), BUILD_CONTENT);
  });

  it("builds what is checked out with --no-fetch", (t) => {
    const fixture = makeFixture(t);
    const head = fixture.git("rev-parse", "HEAD");
    const outcome = fixture.run("--no-fetch");
    assert.equal(outcome.status, 0, outcome.stderr);
    assert.equal(fixture.git("rev-parse", "HEAD"), head);
    assert.equal(readFileSync(fixture.dest, "utf8"), BUILD_CONTENT);
  });

  it("changes nothing with --dry-run", (t) => {
    const fixture = makeFixture(t);
    const before = snapshot(fixture);
    const outcome = fixture.run("--dry-run");
    assert.equal(outcome.status, 0, outcome.stderr);
    assert.match(outcome.stderr, /would fetch upstream and reset --hard to upstream\/main/);
    assert.deepEqual(snapshot(fixture), before);
  });

  it("discards a local commit with --force", (t) => {
    const fixture = makeFixture(t);
    fixture.commit("local work");
    const outcome = fixture.run("--force");
    assert.equal(outcome.status, 0, outcome.stderr);
    assert.equal(fixture.git("rev-parse", "HEAD"), fixture.upstreamTip);
  });

  // Without the `--` after the ref, git cannot tell the tag from the file, and
  // it refuses the reset.
  it("resets to a tag that has the name of a file of the checkout", (t) => {
    const fixture = makeFixture(t);
    const outcome = fixture.run("--force", "--ref", OLD_TAG);
    assert.equal(outcome.status, 0, outcome.stderr);
    assert.equal(fixture.git("rev-parse", "HEAD"), fixture.git("rev-parse", `refs/tags/${OLD_TAG}`));
  });
});

describe("the guards in front of the reset", () => {
  it("refuses a tree with uncommitted changes, and names the file", (t) => {
    const fixture = makeFixture(t);
    writeFileSync(join(fixture.repo, TRACKED_FILE), "work in progress");
    const { stderr } = assertRefused(fixture, () => fixture.run());
    assert.match(stderr, /uncommitted changes/);
    assert.ok(stderr.includes(TRACKED_FILE), stderr);
  });

  it("refuses to discard a local commit, and names the commit and --force", (t) => {
    const fixture = makeFixture(t);
    fixture.commit("local work");
    const { stderr } = assertRefused(fixture, () => fixture.run());
    assert.match(stderr, /HEAD has commits not in upstream\/main/);
    assert.match(stderr, /local work/);
    assert.match(stderr, /--force/);
  });
});

// The tool gave the ref to `sh -c` as text. A shell expands a glob, runs a
// command substitution, and starts a second command at a semicolon.
describe("a --ref that a shell reads as more than one word", () => {
  it("does not run a command substitution in the fetch", (t) => {
    const fixture = makeFixture(t);
    assertRefused(fixture, () => fixture.run("--ref", `${REMOTE}$(touch pwned)/${BRANCH}`));
  });

  it("does not run a second command in the reset", (t) => {
    const fixture = makeFixture(t);
    assertRefused(fixture, () => fixture.run("--force", "--ref", `${BRANCH}; touch pwned`));
  });

  it("does not expand a variable", (t) => {
    const fixture = makeFixture(t);
    assertRefused(fixture, () => fixture.run("--ref", `${BRANCH}$NOT_SET`));
  });

  // Git refuses the ref with a shell and with no shell, so the expansion shows
  // only in the name that git complains about.
  it("does not expand a glob to a file of the checkout", (t) => {
    const fixture = makeFixture(t);
    const { stderr } = assertRefused(fixture, () => fixture.run("--force", "--ref", "v0.4*"));
    assert.ok(!stderr.includes(OLD_TAG), stderr);
  });
});

// Both guards read the standard output and the standard error as one string.
// Thus a warning looked like an answer, and a failure with no text looked like
// a clean tree.
describe("a guard whose git command writes to stderr or fails", () => {
  it("names the bad ref, and does not offer --force", (t) => {
    const fixture = makeFixture(t);
    const { stderr } = assertRefused(fixture, () => fixture.run("--ref", "no-such-ref"));
    assert.match(stderr, /bad revision 'no-such-ref\.\.HEAD'/);
    assert.doesNotMatch(stderr, /HEAD has commits/);
    assert.doesNotMatch(stderr, /--force/);
  });

  it("stops before the reset when the ref is bad, also with --force", (t) => {
    const fixture = makeFixture(t);
    const { stderr } = assertRefused(fixture, () => fixture.run("--force", "--ref", "no-such-ref"));
    assert.match(stderr, /bad revision 'no-such-ref\.\.HEAD'/);
    assert.doesNotMatch(stderr, /git reset/);
  });

  it("does not read a warning about the ref as a commit", (t) => {
    const fixture = makeFixture(t);
    // A tag with the name of the remote branch. Git warns that the name is
    // ambiguous, and it takes the tag, which is the current HEAD.
    fixture.git("tag", `${REMOTE}/${BRANCH}`);
    const outcome = fixture.run();
    assert.match(outcome.stderr, /refname 'upstream\/main' is ambiguous/);
    assert.equal(outcome.status, 0, outcome.stderr);
    assert.equal(readFileSync(fixture.dest, "utf8"), BUILD_CONTENT);
  });

  it("does not read a warning of git status as an uncommitted change", (t) => {
    const fixture = makeFixture(t);
    fixture.git("config", "core.fsmonitor", "/nonexistent/fsmonitor-hook");
    const outcome = fixture.run();
    assert.equal(outcome.status, 0, outcome.stderr);
    assert.equal(fixture.git("rev-parse", "HEAD"), fixture.upstreamTip);
  });

  it("does not read a git status that fails with no output as a clean tree", (t) => {
    const fixture = makeFixture(t);
    const realGit = succeed("sh", ["-c", "command -v git"], fixture.repo, process.env);
    writeFileSync(join(fixture.repo, TRACKED_FILE), "work in progress");
    fixture.fake("git", `[ "$1" = status ] && exit 1\nexec '${realGit}' "$@"`);
    const { stderr } = assertRefused(fixture, () => fixture.run());
    assert.match(stderr, /git status/);
  });
});

describe("a program that is not on the PATH", () => {
  for (const [program, ...args] of [["git"], ["cargo", "--no-fetch"]] as const) {
    it(`stops, and gives the reason why ${program} did not start`, (t) => {
      const fixture = makeFixture(t);
      fixture.uninstall(program);
      const { stderr } = assertRefused(fixture, () => fixture.run(...args));
      assert.ok(stderr.includes(`spawnSync ${program} ENOENT`), stderr);
    });
  }
});

describe("a command line that the tool cannot read", () => {
  it("stops at a flag with a spelling error, and names the flag and --help", (t) => {
    const fixture = makeFixture(t);
    const { stderr } = assertRefused(fixture, () => fixture.run("--dryrun"));
    assert.match(stderr, /--dryrun/);
    assert.match(stderr, /zellij-install --help/);
  });

  it("does not install over the default destination when --dest has no value", (t) => {
    const fixture = makeFixture(t);
    const { stderr } = assertRefused(fixture, () => fixture.runRaw("--repo", fixture.repo, "--dest"));
    assert.match(stderr, /--dest needs a value/);
  });

  it("does not install to a file with the name of the next flag", (t) => {
    const fixture = makeFixture(t);
    const { stderr } = assertRefused(fixture, () =>
      fixture.runRaw("--repo", fixture.repo, "--dest", "--no-fetch"),
    );
    assert.match(stderr, /--dest needs a value/);
  });

  it("still prints the help beside an unknown flag", (t) => {
    const outcome = makeFixture(t).runRaw("--dryrun", "--help");
    assert.equal(outcome.status, 0, outcome.stderr);
    assert.match(outcome.stdout, /--dry-run/);
  });
});

describe("the report of the running servers", () => {
  // lsof writes warnings to stderr and exits 1 when it cannot read one of the
  // processes. The records of the other processes are still correct.
  it("reads the records of lsof when lsof also complains and fails", (t) => {
    const fixture = makeFixture(t);
    const inode = statSync(fixture.dest).ino;
    fixture.fake("ps", `echo '4242 tim ${fixture.dest} --server /tmp/zellij-501/my-session'`);
    fixture.fake(
      "lsof",
      `echo 'lsof: WARNING: cannot stat a file system' >&2\n` +
        `printf '%s\\n' p4242 ftxt i${inode} 'n${fixture.dest}'\nexit 1`,
    );
    const outcome = fixture.run("--status");
    assert.equal(outcome.status, 0, outcome.stderr);
    assert.match(outcome.stderr, /my-session\s+pid 4242\s+current/);
  });

  it("gives the reason when ps fails, and does not say that no server runs", (t) => {
    const fixture = makeFixture(t);
    fixture.fake("ps", `echo 'ps: cannot read the process table' >&2\nexit 1`);
    const outcome = fixture.run("--no-fetch");
    assert.equal(outcome.status, 0, outcome.stderr);
    assert.equal(readFileSync(fixture.dest, "utf8"), BUILD_CONTENT);
    assert.ok(outcome.stderr.includes("ps: cannot read the process table"), outcome.stderr);
    assert.doesNotMatch(outcome.stderr, /· none/);
  });

  it("gives the reason when lsof does not start, and calls no server stale", (t) => {
    const fixture = makeFixture(t);
    fixture.fake("ps", `echo '4242 tim ${fixture.dest} --server /tmp/zellij-501/my-session'`);
    fixture.uninstall("lsof");
    const outcome = fixture.run("--status");
    assert.equal(outcome.status, 1, outcome.stderr);
    assert.ok(outcome.stderr.includes("spawnSync lsof ENOENT"), outcome.stderr);
    assert.doesNotMatch(outcome.stderr, /stale|kill-session/);
  });

  // The report is the only work of --status. After an install, the same failure
  // keeps the status 0, because the install succeeded.
  it("fails with --status when ps fails", (t) => {
    const fixture = makeFixture(t);
    fixture.fake("ps", `echo 'ps: cannot read the process table' >&2\nexit 1`);
    const outcome = fixture.run("--status");
    assert.equal(outcome.status, 1, outcome.stderr);
    assert.ok(outcome.stderr.includes("ps: cannot read the process table"), outcome.stderr);
  });
});
