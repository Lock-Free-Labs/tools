#!/usr/bin/env -S npx tsx
// zellij-install — refresh the zellij checkout from upstream, build it, prove the
// build actually carries the process-table fix, install it, and report which
// running servers are still executing the old image.
//
// The verification gate is the point. Upstream removed zellij's `ps` shell-out in
// #5324, but every build since v0.44.3 still reports version 0.45.0 — so
// `zellij --version` cannot tell a fixed binary from an unfixed one. Only the
// absence of the embedded `ps` argument vector can, which is what this checks
// before it will overwrite anything.
//
//   zellij-install                 → fetch, reset to upstream/main, build, verify, install
//   zellij-install --no-fetch      → build and install what is already checked out
//   zellij-install --dry-run       → say what would happen, touch nothing
//   zellij-install --status        → skip the build; just report running servers

import { spawnSync } from "node:child_process";
import {
  copyFileSync,
  existsSync,
  readFileSync,
  realpathSync,
  rmSync,
  statSync,
} from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

// ─── constants ──────────────────────────────────────────────────────────────

/** The argument vector a pre-#5324 zellij hands to `ps`. Present in `-ao`
 *  (machine-wide, tty-filtered, ~1.6s on a busy Mac) and `-Ao` (no tty filter,
 *  ~0.1s) builds alike — both scan the whole process table, so both fail the
 *  gate. A build carrying the fix has no `ps` call left to embed. */
const PS_DISCOVERY_MARKER = "ppid,args";

const DEFAULT_REPO = join(homedir(), "code", "zellij");
const DEFAULT_DEST = join(homedir(), ".local", "bin", "zellij");
const DEFAULT_REF = "upstream/main";
const BUILT_BINARY = join("target", "release", "zellij");
const SERVER_FLAG = "--server";
const ZELLIJ_BASENAME = "zellij";

const TICK = "✔";
const CROSS = "✘";
const WARN = "▲";
const DOT = "·";

// ─── branded types ──────────────────────────────────────────────────────────

export type Pid = number & { readonly __brand: "Pid" };
export type Inode = number & { readonly __brand: "Inode" };

/** Narrows a raw number to a process id. */
export const asPid = (value: number): Pid => value as Pid;

/** Narrows a raw number to a filesystem inode number. */
export const asInode = (value: number): Inode => value as Inode;

export interface ZellijServer {
  readonly pid: Pid;
  readonly user: string;
  readonly session: string;
  readonly executable: string;
}

/** `current` = running the inode we just installed. `stale` = the install path
 *  moved underneath it, so it still executes the old image until restarted.
 *  `foreign` = a binary this install does not manage (another prefix, another
 *  user), which we can report but never fix. */
export type ServerStatus = "current" | "stale" | "foreign";

export interface ServerVerdict {
  readonly server: ZellijServer;
  readonly status: ServerStatus;
  readonly runningInode: Inode | null;
}

// ─── pure logic ─────────────────────────────────────────────────────────────

/**
 * Reports whether a zellij binary still discovers pane commands by shelling out
 * to `ps`, which is the pre-#5324 behaviour.
 *
 * @param binaryStrings The binary's contents decoded so that every byte maps to
 *   one character (`latin1`), or the output of `strings` over it.
 * @returns `true` if the `ps` argument vector is still embedded.
 */
export function shellsOutToPs(binaryStrings: string): boolean {
  return binaryStrings.includes(PS_DISCOVERY_MARKER);
}

/**
 * Derives the remote to fetch before resolving a ref.
 *
 * @param ref A ref such as `upstream/main`, `origin/main`, or a local `main`.
 * @returns The remote name, or `null` when the ref is purely local and there is
 *   nothing to fetch.
 */
export function remoteForRef(ref: string): string | null {
  const slash = ref.indexOf("/");
  return slash === -1 ? null : ref.slice(0, slash);
}

/**
 * Extracts the running zellij *servers* from `ps -Ao pid=,user=,args=` output.
 *
 * Client processes (`zellij a <session>`) are deliberately excluded: they hold
 * no panes, spawn no discovery scans, and restarting one fixes nothing.
 *
 * @param psOutput Raw `ps` output, one process per line.
 * @returns One entry per server, in the order `ps` reported them.
 */
export function parseZellijServers(psOutput: string): ZellijServer[] {
  const servers: ZellijServer[] = [];
  for (const line of psOutput.split("\n")) {
    const trimmed = line.trim();
    if (trimmed === "") continue;

    const match = /^(\d+)\s+(\S+)\s+(.*)$/.exec(trimmed);
    if (match === null) continue;
    const [, rawPid, user, command] = match;
    if (rawPid === undefined || user === undefined || command === undefined) continue;

    const fields = command.split(/\s+/);
    const executable = fields[0];
    if (executable === undefined) continue;
    if (!executable.endsWith(ZELLIJ_BASENAME)) continue;

    const flagIndex = fields.indexOf(SERVER_FLAG);
    if (flagIndex === -1) continue;
    const socketPath = fields[flagIndex + 1];
    if (socketPath === undefined) continue;

    const session = socketPath.split("/").filter(Boolean).pop();
    if (session === undefined) continue;

    servers.push({ pid: asPid(Number(rawPid)), user, session, executable });
  }
  return servers;
}

/**
 * Decides, for each running server, whether it is executing the binary that was
 * just installed.
 *
 * A server holds its executable open by inode, so replacing the file on disk
 * leaves every already-running server on the old image indefinitely — the whole
 * reason this report exists.
 *
 * @param servers Servers discovered by {@link parseZellijServers}.
 * @param runningInodeByPid Inode each server actually has open, where readable.
 * @param installedInode Inode of the binary now at `installPath`.
 * @param installPath Destination this run installed to.
 * @returns One verdict per server, in the order given.
 */
export function classifyServers(
  servers: readonly ZellijServer[],
  runningInodeByPid: ReadonlyMap<Pid, Inode>,
  installedInode: Inode,
  installPath: string,
): ServerVerdict[] {
  return servers.map((server) => {
    const runningInode = runningInodeByPid.get(server.pid) ?? null;
    if (server.executable !== installPath) {
      return { server, status: "foreign" as const, runningInode };
    }
    const status = runningInode === installedInode ? "current" : "stale";
    return { server, status, runningInode };
  });
}

// ─── process helpers ────────────────────────────────────────────────────────
//
// Both helpers take the arguments as an array and start no shell. The user types
// `--ref`, and a shell expands it before git reads it.

interface Run {
  readonly ok: boolean;
  /** False when the program did not start, or when node stopped it. */
  readonly completed: boolean;
  /** The data. */
  readonly stdout: string;
  /** Text for a person, and the reason when the program did not start. */
  readonly stderr: string;
}

/** Runs a program to its end, and gives what it wrote. */
const run = (program: string, args: readonly string[], cwd?: string): Run => {
  const r = spawnSync(program, args, { cwd, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] });
  return {
    ok: r.status === 0,
    completed: r.error === undefined,
    stdout: (r.stdout ?? "").trim(),
    stderr: `${r.stderr ?? ""}\n${r.error?.message ?? ""}`.trim(),
  };
};

/** Runs a program on the terminal of the user, and tells if it succeeded. */
const stream = (program: string, args: readonly string[], cwd: string): boolean => {
  process.stderr.write(`\n  $ ${[program, ...args].join(" ")}\n\n`);
  const r = spawnSync(program, args, { cwd, stdio: "inherit" });
  // A program that did not start wrote nothing itself.
  if (r.error !== undefined) process.stderr.write(`${r.error.message}\n`);
  return r.status === 0;
};

const die = (message: string): never => {
  process.stderr.write(`\n${CROSS} ${message}\n`);
  process.exit(1);
};

/**
 * Asks git a question whose answer decides if a reset is safe.
 *
 * Stops the tool when git cannot answer. A failed command is not an answer: its
 * empty output looks like "nothing to lose", and its error text looks like data.
 *
 * @param repo The checkout to ask about.
 * @param args The arguments of git.
 * @param nextStep What the user must do when git cannot answer.
 * @returns The standard output of git, without its warnings.
 */
function askGit(repo: string, args: readonly string[], nextStep: string): string {
  const answer = run("git", args, repo);
  if (!answer.ok) {
    die(
      `\`git ${args.join(" ")}\` failed in ${repo}, so nothing was reset:\n\n` +
        `${answer.stderr || "(git gave no reason)"}\n\n${nextStep}`,
    );
  }
  return answer.stdout;
}

/** The reason why the tool cannot tell which servers run the old binary. */
class ReportError extends Error {}

/**
 * Reads the inode each process currently has open as its executable text.
 *
 * Processes owned by other users are silently absent: `lsof` cannot see them
 * without privileges, and they are classified `foreign` anyway.
 *
 * @throws {ReportError} When lsof did not start, or when node stopped it.
 */
function readRunningInodes(pids: readonly Pid[]): Map<Pid, Inode> {
  const inodes = new Map<Pid, Inode>();
  if (pids.length === 0) return inodes;

  // lsof fails when it cannot read one of the processes, and it still gives the
  // records of the others. Thus the exit status of an lsof that completed says
  // nothing here. An lsof that did not complete gives no answer at all.
  const { completed, stdout, stderr } = run("lsof", ["-p", pids.join(","), "-Fpfin"]);
  if (!completed) throw new ReportError(`lsof failed: ${stderr}`);
  let pid: Pid | null = null;
  let isText = false;
  let inode: Inode | null = null;

  for (const line of stdout.split("\n")) {
    const tag = line[0];
    const value = line.slice(1);
    if (tag === "p") {
      pid = asPid(Number(value));
      isText = false;
      inode = null;
    } else if (tag === "f") {
      isText = value === "txt";
      inode = null;
    } else if (tag === "i") {
      inode = asInode(Number(value));
    } else if (tag === "n") {
      if (pid !== null && isText && inode !== null && value.endsWith(ZELLIJ_BASENAME)) {
        inodes.set(pid, inode);
      }
    }
  }
  return inodes;
}

/**
 * Gathers every running zellij server and decides which ones are stale.
 *
 * @throws {ReportError} When ps fails, or when lsof does not complete.
 */
function serverReport(installedInode: Inode, installPath: string): ServerVerdict[] {
  const { ok, stdout, stderr } = run("ps", ["-Ao", "pid=,user=,args="]);
  if (!ok) throw new ReportError(`ps failed: ${stderr || "(ps gave no reason)"}`);
  const servers = parseZellijServers(stdout);
  return classifyServers(servers, readRunningInodes(servers.map((s) => s.pid)), installedInode, installPath);
}

const REPORT_HEADING = "\n  running servers\n";

function printReport(verdicts: readonly ServerVerdict[], installPath: string): void {
  const stale = verdicts.filter((v) => v.status === "stale");
  const foreign = verdicts.filter((v) => v.status === "foreign");
  const current = verdicts.filter((v) => v.status === "current");

  process.stderr.write(REPORT_HEADING);
  if (verdicts.length === 0) process.stderr.write(`    ${DOT} none\n`);
  for (const { server, status } of verdicts) {
    const mark = status === "current" ? TICK : status === "stale" ? WARN : DOT;
    process.stderr.write(
      `    ${mark} ${server.session.padEnd(16)} pid ${String(server.pid).padEnd(7)} ${status.padEnd(8)} ${
        status === "foreign" ? server.executable : ""
      }\n`,
    );
  }

  if (stale.length > 0) {
    process.stderr.write(
      `\n  ${WARN} ${stale.length} server(s) still run the previous ${installPath} image.\n` +
        `    They keep the old binary open by inode and will not pick this up until restarted:\n\n`,
    );
    for (const { server } of stale) {
      process.stderr.write(`      zellij kill-session ${server.session}   # then reattach\n`);
    }
  }
  if (foreign.length > 0) {
    process.stderr.write(
      `\n  ${DOT} ${foreign.length} server(s) run a binary this install does not manage.\n` +
        `    Check them separately — an old one here slows the whole machine down.\n`,
    );
  }
  if (stale.length === 0 && foreign.length === 0 && current.length > 0) {
    process.stderr.write(`\n  ${TICK} every running server is on the freshly installed binary.\n`);
  }
}

/**
 * Prints the report of the running servers, or the reason why the tool cannot
 * make it.
 *
 * @param installedInode Inode of the binary now at `installPath`.
 * @param installPath The install destination.
 * @returns `true` if the tool made the report.
 */
function reportServers(installedInode: Inode, installPath: string): boolean {
  try {
    printReport(serverReport(installedInode, installPath), installPath);
    return true;
  } catch (error) {
    if (!(error instanceof ReportError)) throw error;
    process.stderr.write(REPORT_HEADING);
    process.stderr.write(`    ${WARN} the state of the servers is unknown. ${error.message}\n`);
    process.stderr.write(`    Correct the problem, then run \`zellij-install --status --dest ${installPath}\`.\n`);
    return false;
  }
}

// ─── orchestration ──────────────────────────────────────────────────────────

export interface Options {
  readonly repo: string;
  readonly dest: string;
  readonly ref: string;
  readonly fetch: boolean;
  readonly dryRun: boolean;
  readonly statusOnly: boolean;
  readonly force: boolean;
}

/** Each option that takes a value, with the value of a run that does not give it.
 *  This table and {@link FLAGS} are the whole vocabulary of the command line. */
const VALUE_OPTIONS = {
  "--repo": DEFAULT_REPO,
  "--dest": DEFAULT_DEST,
  "--ref": DEFAULT_REF,
} as const;

/** Each option that takes no value. */
const FLAGS = ["--no-fetch", "--dry-run", "--status", "--force"] as const;

type ValueOption = keyof typeof VALUE_OPTIONS;
type Flag = (typeof FLAGS)[number];

const isValueOption = (token: string): token is ValueOption => Object.hasOwn(VALUE_OPTIONS, token);
const isFlag = (token: string): token is Flag => (FLAGS as readonly string[]).includes(token);

/** A command line that the tool cannot read. */
export class UsageError extends Error {}

/**
 * Reads the command line.
 *
 * A run with no flag discards commits and replaces the installed binary, so a
 * token that this function does not know is never ignored: `--dryrun` must not
 * become the full run. If an option occurs two times, the last value wins.
 *
 * @param argv The arguments after the name of the script, without `--help`.
 * @returns The options of the run.
 * @throws {UsageError} For an unknown option, for a stray argument, and for an
 *   option whose value is missing, is empty, or starts with a dash. Git reads a
 *   ref that starts with a dash as an option.
 */
export function parseOptions(argv: readonly string[]): Options {
  const values: Record<ValueOption, string> = { ...VALUE_OPTIONS };
  const flags = new Set<Flag>();

  const tokens = argv.values();
  for (const token of tokens) {
    if (isFlag(token)) {
      flags.add(token);
    } else if (isValueOption(token)) {
      const value = tokens.next().value;
      if (value === undefined) {
        throw new UsageError(`${token} needs a value, and the command line ends after it.`);
      }
      if (value === "" || value.startsWith("-")) {
        throw new UsageError(`${token} needs a value, and ${JSON.stringify(value)} is not one.`);
      }
      values[token] = value;
    } else if (token.startsWith("-")) {
      throw new UsageError(`unknown option: ${token}`);
    } else {
      throw new UsageError(`unexpected argument: ${JSON.stringify(token)}`);
    }
  }

  return {
    repo: values["--repo"],
    dest: values["--dest"],
    ref: values["--ref"],
    fetch: !flags.has("--no-fetch"),
    dryRun: flags.has("--dry-run"),
    statusOnly: flags.has("--status"),
    force: flags.has("--force"),
  };
}

/** Reads the command line, and stops the tool when that is not possible. */
function optionsOrDie(argv: readonly string[]): Options {
  try {
    return parseOptions(argv);
  } catch (error) {
    if (!(error instanceof UsageError)) throw error;
    return die(`${error.message}\n\nNothing was changed. Run \`zellij-install --help\` to see the options.`);
  }
}

const USAGE = `zellij-install — build zellij from upstream and install it, only if the build carries the ps fix

  --repo <path>   zellij checkout             (default ${DEFAULT_REPO})
  --dest <path>   install destination         (default ${DEFAULT_DEST})
  --ref <ref>     ref to reset the repo to    (default ${DEFAULT_REF})
  --no-fetch      build what is checked out; do not fetch or reset
  --dry-run       report the plan, change nothing
  --status        skip build/install; only report running servers
  --force         allow discarding local commits not present in --ref
`;

function main(): void {
  const argv = process.argv.slice(2);
  if (argv.includes("--help") || argv.includes("-h")) {
    process.stdout.write(USAGE);
    return;
  }
  const opts = optionsOrDie(argv);

  if (opts.statusOnly) {
    const inode = existsSync(opts.dest) ? asInode(statSync(opts.dest).ino) : asInode(-1);
    if (!reportServers(inode, opts.dest)) process.exitCode = 1;
    return;
  }

  if (!existsSync(join(opts.repo, ".git"))) die(`not a git checkout: ${opts.repo}`);

  // A reset --hard is unrecoverable for uncommitted work, so refuse to run over
  // a dirty tree rather than deciding on the user's behalf what is disposable.
  if (opts.fetch) {
    const dirty = askGit(
      opts.repo,
      ["status", "--porcelain", "--untracked-files=no"],
      "Correct the problem that git reports, then run zellij-install again.",
    );
    if (dirty !== "") {
      die(`${opts.repo} has uncommitted changes; commit or stash first:\n\n${dirty}`);
    }
  }

  process.stderr.write(`\n  repo   ${opts.repo}\n  dest   ${opts.dest}\n  ref    ${opts.ref}\n`);

  if (opts.fetch) {
    const remote = remoteForRef(opts.ref);
    if (opts.dryRun) {
      const fetchPlan = remote === null ? "would not fetch (local ref)" : `would fetch ${remote}`;
      process.stderr.write(`\n  ${DOT} ${fetchPlan} and reset --hard to ${opts.ref}\n`);
    } else {
      if (remote !== null && !stream("git", ["fetch", remote], opts.repo)) {
        die(`git fetch ${remote} failed`);
      }

      // Commits on the checked-out branch that the target ref does not contain
      // would be destroyed by the reset. That is almost always a mistake.
      // The `--` tells git that the ref is a revision and not a file name.
      const ahead = askGit(
        opts.repo,
        ["log", "--oneline", `${opts.ref}..HEAD`, "--"],
        "Give --ref a branch, a tag, or a commit of that checkout.\n" +
          "`git branch --all` and `git tag` list the names.",
      );
      if (ahead !== "" && !opts.force) {
        die(
          `HEAD has commits not in ${opts.ref}; reset --hard would discard them.\n` +
            `Re-run with --force if that is intended:\n\n${ahead}`,
        );
      }
      if (!stream("git", ["reset", "--hard", opts.ref, "--"], opts.repo)) die("git reset failed");
    }
  }

  const built = join(opts.repo, BUILT_BINARY);
  if (opts.dryRun) {
    process.stderr.write(`  ${DOT} would build, verify, and install to ${opts.dest}\n\n`);
    return;
  }

  if (!stream("cargo", ["build", "--release"], opts.repo)) die("cargo build --release failed");
  if (!existsSync(built)) die(`build reported success but ${built} is missing`);

  // The gate. latin1 maps every byte to one character, so an ASCII marker is
  // found exactly without UTF-8 decoding mangling the binary.
  if (shellsOutToPs(readFileSync(built, "latin1"))) {
    die(
      `refusing to install: the build at ${built} still shells out to \`ps\`.\n` +
        `  It embeds "${PS_DISCOVERY_MARKER}", so it predates zellij#5324 regardless of what\n` +
        `  \`--version\` reports. Check that ${opts.ref} really contains the fix.`,
    );
  }
  process.stderr.write(`\n${TICK} verified: no \`ps\` process-table scan in the build\n`);

  // Copying over the destination in place gets the new binary SIGKILLed on
  // macOS — the kernel caches the code signature against the vnode, and an
  // overwritten file fails validation on exec. Unlinking first gives a new one.
  rmSync(opts.dest, { force: true });
  copyFileSync(built, opts.dest);
  const installedInode = asInode(statSync(opts.dest).ino);
  process.stderr.write(`${TICK} installed ${opts.dest} (inode ${installedInode})\n`);

  // The install succeeded, thus a report that failed does not change the status.
  reportServers(installedInode, opts.dest);
  process.stderr.write("\n");
}

// Only run the CLI when executed directly, so the tests can import the pure
// functions without the script trying to build anything. Compared through
// realpath, because the installed entrypoint is a symlink named `zellij-install`
// with no extension — matching on the filename alone makes the installed
// command a silent no-op.
function invokedDirectly(): boolean {
  const entry = process.argv[1];
  if (entry === undefined) return false;
  try {
    return realpathSync(entry) === realpathSync(fileURLToPath(import.meta.url));
  } catch {
    return false;
  }
}

if (invokedDirectly()) main();
