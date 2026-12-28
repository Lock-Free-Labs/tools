# op-cache

- 1Password credential cache with retry logic, atomic writes, and worktree support. Wraps `op read`
  so repeated calls don't re-hit 1Password (or trigger Touch ID) for every secret. Supports text and
  binary secrets, env-var overrides, cache invalidation, and includes worktree hooks for automatic
  setup. Its `list-fields` subcommand lists the fields of a 1Password item whose label matches a
  prefix, which is how `vpn-tunnel` finds the several WireGuard credentials that live on one item.
  Required by other tools in this repo (e.g. `vpn-tunnel`).
- The 1Password prompt names only the application above the caller. In a zellij pane, it names
  "zellij", whichever of the sessions asked. Thus, before each run of `op`, op-cache names the
  caller itself. A cache hit and an `--env-var` override run no `op`, thus they do neither step.
  A failure of either step prints one warning on stderr and never stops the read. The stdout of
  op-cache does not change.
- An automated job can read with no approval. See
  [Read with no approval](#read-with-no-approval-a-service-account-token).
- On macOS, op-cache shows a notification at the same time as the 1Password prompt:

  ```text
  op-cache → 1Password
  earth-science-d4 · earth-science
  op://Private/cloudflare-fastip-deploy/credential
  ```

  The subtitle is the Claude Code session and the zellij session. When both are absent, it is the
  name of the repo directory. A retry adds `(attempt 2 of 3)` to the title. Set
  `OP_CACHE_NOTIFY=0` to turn the notification off. macOS shows the notification under Script
  Editor, because `osascript` posts it as `com.apple.ScriptEditor2`. If no notification appears,
  allow notifications for Script Editor in System Settings → Notifications. With a service account
  token, 1Password shows no prompt, thus op-cache shows no notification.
- op-cache writes an audit trail to `$XDG_STATE_HOME/op-cache/audit.jsonl`. When
  `XDG_STATE_HOME` is unset, empty, or relative, the file is `~/.local/state/op-cache/audit.jsonl`.
  The audit trail has no switch. Each line is one JSON record, of one of two kinds:
  - `op_start`, before `op` runs: the time, the `request_id`, the attempt, the operation (`read`,
    `read-binary`, or `item-get` for `list-fields` and for the library function `field_labels`),
    the reference (`op://<vault>/<item>` for `field_labels`), the working directory, the cache
    file (empty for `field_labels`, which reads no cache), the zellij session and pane,
    `TERM_PROGRAM`, the Claude Code session, and the chain of ancestor processes (at most 32, each
    command line cut to 1024 bytes). The Claude Code
    session is the nearest ancestor that has a file `sessions/<pid>.json` in `$CLAUDE_CONFIG_DIR`,
    else in `~/.claude`. A file whose `startedAt` is earlier than the start of that ancestor is
    skipped, because that PID now belongs to a different process. The lookup then continues to the
    next ancestor.
  - `op_end`, after `op` returns, with the same `request_id`: the `outcome` (`ok`, `empty`,
    `failed`, or `spawn_error`), the `exit_code`, and the `duration_ms`. An `empty` outcome means
    `op` exited 0 but gave no value, and op-cache tries again as after a failure. An `empty` or a
    `failed` record holds the first 512 bytes of the stderr of `op`, in `op_stderr`. That text
    shows if the person denied or dismissed the prompt. A `spawn_error` record holds the reason
    in `error`.
- The audit trail never holds a secret or the stdout of `op`. But a command line of an ancestor can
  hold a secret of a different program, thus the directory has mode 0700 and the file mode 0600.
  To see who asked recently:

  ```sh
  jq -c 'select(.event=="op_start") | {time, reference, claude: .claude.name, zellij_session}' ~/.local/state/op-cache/audit.jsonl | tail
  ```

- To install: `cargo install --git https://github.com/timmattison/tools op-cache`

## Read with no approval: a service account token

The 1Password desktop app asks a person to approve each new session. An automated job has no such
person, and a headless host has no desktop app. A
[1Password service account](https://www.1password.dev/service-accounts/get-started/) is an identity
for a machine. op-cache reads its token from a file and gives it to `op` only, thus no other process
gets it from the environment.

### Set it up

1. Make a service account that can only read, and only the vaults that the job needs:

   ```sh
   op service-account create <name> --vault <vault>:read_items
   ```

   `op` shows the token one time only. Keep it in 1Password.
2. On the host of the job, write the token file. Run this command, paste the token, press Enter, and
   then press Ctrl-D:

   ```sh
   (
     case "${XDG_CONFIG_HOME-}" in /*) dir=$XDG_CONFIG_HOME/op-cache ;; *) dir=$HOME/.config/op-cache ;; esac
     file=$dir/service-account-token
     umask 077 && mkdir -p "$dir" && touch "$file" && chmod 600 "$file" && cat >| "$file"
   )
   ```

   The file has mode 0600 before the token goes into it, also when it exists already. The token goes
   to `cat`, thus it is not in the shell history and not on a command line, which each user of the
   host can read.

The file is `$XDG_CONFIG_HOME/op-cache/service-account-token`. When `XDG_CONFIG_HOME` is unset,
empty, or relative, the file is `~/.config/op-cache/service-account-token`. To use the desktop app
again, remove the file.

### What op uses

Before the first attempt of each read that needs `op`, op-cache finds the credentials in this order:

1. If `OP_SERVICE_ACCOUNT_TOKEN`, `OP_CONNECT_HOST`, or `OP_CONNECT_TOKEN` is set and not empty,
   op-cache does not read the file, and `op` gets the environment as it is.
2. Else, if the file exists, `op` gets its token in `OP_SERVICE_ACCOUNT_TOKEN`, and
   `OP_BIOMETRIC_UNLOCK_ENABLED=false`. op-cache removes an empty `OP_CONNECT_HOST` and an empty
   `OP_CONNECT_TOKEN`, because `op` ignores the token when they are set.
3. Else, `op` uses the desktop app.

A cache hit and an `--env-var` override do not read the file.

op-cache never goes from the token to the desktop app. That prompt has no person who sees it, and
the job then waits. When the file exists but is not correct, op-cache stops before it starts `op`,
and the error gives the path and the next step:

| Condition | Next step |
| --- | --- |
| The group or other users have a permission on the file (Unix) | `chmod 600 <path>` |
| The file is empty, is not UTF-8, does not start with `ops_`, or holds white space or a control character inside the token | Write the token to the file again |
| op-cache cannot read the file, or it is not a regular file | Correct the file or remove it |

When the file is correct but `op` gives no value after three attempts, the error names the file.
Then make sure that the service account can read the vault.

### The limits and the risk

- A service account can never read the built-in `Private`, `Personal`, or `Employee` vault, or the
  default `Shared` vault. `ufa`, `vpn-tunnel`, and `r2-bucket-cleaner` read the `Private` vault, thus
  their reads fail on a host that has the token file.
- You cannot change the vaults or the permissions of a service account after you make it. Make a new
  one, and do step 2 of [Set it up](#set-it-up) again with its token.
- 1Password [limits the requests](https://www.1password.dev/service-accounts/rate-limits/). All
  service accounts of an individual or a Families account together have 1,000 requests in 24 hours.
  One `op read` uses 3 requests, and op-cache tries a read that fails 3 times. A cache hit uses none.
- A person who gets the token can read each vault of that service account. The file holds the token
  as plain text, thus give each host its own service account with only the vaults that it needs. If a
  token leaks, delete the service account.
