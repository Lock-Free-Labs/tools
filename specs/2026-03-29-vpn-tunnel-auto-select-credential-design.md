# vpn-tunnel: Auto-Select Unused WireGuard Credential

**Issue:** #191, changed by issue #540
**Date:** 2026-03-29, changed on 2026-12-28

Issue #540 moved the selection of the key from `generate` to the start of the tunnel. This spec
describes the design after that change. The text before the change is in the git history of this file.

## Problem

`vpn-tunnel generate` used one credential field of 1Password for every tunnel. When two projects need a tunnel at the same time, the second tunnel disconnects the first, because both use the same WireGuard key.

Issue #191 selected a free credential in `generate`, and wrote its key into the `.env` file of the directory. That design left three defects, which issue #540 removes:

- Two `generate` runs into two directories, before either tunnel starts, selected the same key.
- Each tunnel directory held a secret.
- A key that changed in 1Password reached a tunnel only through a new `generate` run.

## Solution Overview

1. `op-cache` can list all credential fields of one 1Password item.
2. `vpn-tunnel generate` writes no key. It records what a start needs: the 1Password item and the name of the gluetun container.
3. `vpn-tunnel up` and `vpn-tunnel restart` select the credential when the tunnel starts. They give its key to `docker compose up` through the environment of that process.
4. `up` and `restart` record the label of the credential, and `status` shows it.

## Design

### 1. op-cache Library Changes

**New method on `OpCache`:**

```rust
pub struct ItemField {
    pub label: String,
    pub value: String,
}

pub fn read_item_fields(
    &self,
    op_path: &OpPath,
    field_prefix: &str,
) -> Result<Vec<ItemField>>
```

**Behavior:**
- Runs `op item get --vault <vault> --format json -- <item>` through the 1Password CLI. The run goes through `OpRun`, the one entrance to `op`, as a read does. So each attempt writes an `op_start` and an `op_end` record with the operation `item-get` to the audit trail, and shows the notification that names the caller. The item comes after `--`, so op never reads a title that starts with `-` as a flag
- Parses the JSON response and keeps the fields whose `label` equals `field_prefix` or starts with `field_prefix-`
- Returns a `Vec<ItemField>` sorted alphabetically by label (`credential` before `credential-2`, etc.)
- Caches only the matching fields in the cache file, under the synthetic key `<item path>/__item_fields__/<field_prefix>`, for example `op://Private/ProtonVPN WireGuard key/__item_fields__/credential`. The cached value is the serialized list of `(label, value)` pairs. The write reads the cache file again after the `op` call, thus it keeps a change that a different process made during that call. The entry has no expiry. `OpCache::invalidate` removes it, with each other field list of that item, so that the next call reads a credential added in 1Password. `vpn-tunnel` keeps its cache in a file of its own (section 3), and `vpn-tunnel invalidate` does this work for that file
- Uses the same retry logic as `read()`: 3 attempts, with a linear wait of `RETRY_DELAY_MS * attempt` (1 s, then 2 s) between them. Output that is not JSON is an error at once, with no further attempt
- Returns an error if no fields match the prefix
- The `op-cache list-fields <item path> [--prefix credential]` subcommand prints the labels of the matching fields, and never their values

**OpPath changes:**
- `--op-path` now expects an item-level path: `op://vault/item` (no trailing field segment)
- The default changes from `op://Private/ProtonVPN WireGuard key/credential` to `op://Private/ProtonVPN WireGuard key`
- This is a breaking change for anyone who customized `--op-path` with a field-level path

### 2. The Tunnel Directory

`generate` does these steps:

1. **Read the item.** Read the credential fields of `--op-path` through op-cache. A path that names no item, or an item with no `credential` field, stops `generate` before it writes a file. This read fills the op-cache file of the user. No file of the tunnel directory gets a key.
2. **Write the files.** Write the compose file, the scripts, and the record. `generate` does not run Docker.

**The record** is in the `.env` file of the directory, with mode 600. No line of it is a secret:

```
VPN_TUNNEL_OP_PATH=op://Private/ProtonVPN WireGuard key
VPN_TUNNEL_CONTAINER=vpn-gluetun
CREDENTIAL_FIELD=credential-2
```

- `generate` writes the complete file again, so that no key of an older version stays. It keeps the `CREDENTIAL_FIELD` line, because that label names the credential of the last start.
- A start changes only the `CREDENTIAL_FIELD` line, in one step. Compose reads the file too, and a person can add a variable to it, for example `TZ`.

**The compose file** gives the key variable an empty default: `WIREGUARD_PRIVATE_KEY=${WIREGUARD_PRIVATE_KEY:-}`. Compose puts variables into the file for every command, not only for `up`. Docker Compose 5.8.1 gave these results for `docker compose config --quiet` with no key in the environment:

| Form | Exit status | Standard error |
| --- | --- | --- |
| `${WIREGUARD_PRIVATE_KEY}` | 0 | one warning about an unset variable |
| `${WIREGUARD_PRIVATE_KEY:?text}` | 1 | the error, and the command stops |
| `${WIREGUARD_PRIVATE_KEY:-}` | 0 | nothing |

**The scripts** `start.sh` and `restart.sh` run `vpn-tunnel up` and `vpn-tunnel restart` for their own directory. The other scripts call `docker compose`, which needs no key. Each of the five scripts finds its own directory through a symlink. A script that cannot find it does nothing.

**A routed service** goes into the file `docker-compose.override.yml` in the tunnel directory. `network_mode: "service:<name>"` finds only a service of the same compose project, and compose reads that file with no option. `vpn-tunnel up` then starts the tunnel and the service. The tool documents this file, and it never writes it.

### 3. The Start of a Tunnel

`up` and `restart` do these steps:

1. **Take the turn.** All starts of one user share the lock `start.lock` in the config directory of `vpn-tunnel`. A run holds the lock from the selection until `docker compose up` returns, because Docker reports the key of a tunnel only after its container runs. A run that waits says so on standard error. The system releases the lock of a process that ends, thus a crash blocks no other run.
2. **Read the record** of the directory.
3. **Read the credentials** through op-cache. The cache is `.op-cache.json` in the config directory of `vpn-tunnel`: one file for each user, with mode 600. Its location depends on no working directory and on no git repository, thus `generate` and `up` use the same cache. `vpn-tunnel invalidate [--op-path <item>]` forgets the credentials of one item.
4. **Detect in-use keys:** Run `docker ps -q --no-trunc` to get the ID of every running container. With no ID, run no `docker inspect`, because `docker inspect` with no target fails. Otherwise run one `docker inspect --format '{{json .Name}}\t{{json .Config.Env}}'` over all IDs. Docker prints one line per container, and JSON escapes a tab or a newline inside a value, so the tab is a safe separator. A container whose environment carries `WIREGUARD_PRIVATE_KEY` holds that key, whatever its image. The image is not read: after a pull moves a tag, `docker ps` shows the image ID in place of `qmcgaw/gluetun:<tag>`, and a mirror such as `ghcr.io/qdm12/gluetun` has another name, so an image filter hides a running tunnel and hands its key to a second one. A line that cannot be parsed is an error, and the error names the line number and never the line, because the line holds environment values.
5. **Stop on a docker failure:** A `docker ps` or `docker inspect` that cannot be started or exits non-zero stops the start, reporting the docker stderr. A stopped daemon or a permission error must not read as "no tunnels are running", because that hands out a key a running tunnel already holds. One non-zero exit is not a failure: a `docker inspect` whose stderr holds only `no such object: <id>` lines, each for an ID that `docker ps` listed. Such a container was removed between the two calls, so it holds no key, and docker still prints the other containers.
6. **Select the credential.** The first rule that applies selects it:
   1. **The key of the own running tunnel.** Keep a credential whose key a running container with the recorded name holds, when no running container of another name holds that key. Docker refuses two containers of one name, so that container is the tunnel of this directory, or a tunnel that cannot run beside it. Compose then finds no change and does not create the container again. When the key left 1Password, no credential holds it, and a different rule gives the tunnel a new key.
   2. **The credential of the last start.** Select the credential with the recorded label, when no running container holds its key. A label matches a whole label.
   3. **The first free credential,** whose key no running container holds.
7. **Error if all in use:** Name the container that holds each key:
   ```
   error: every WireGuard credential is held by a running tunnel

     credential           -> held by scraper-gluetun
     credential-2         -> held by vpn-gluetun

   Add another credential to the item in 1Password, then run
     vpn-tunnel invalidate --op-path 'op://Private/ProtonVPN WireGuard key'
   and start this tunnel again. The cache keeps the old list of credentials until then.
   Or stop an existing tunnel with: vpn-tunnel down --dir <path>
   ```
8. **Stop the tunnel.** Only `restart` does this step, with `docker compose down`. The selection comes before the stop, so a restart that finds no key leaves the tunnel in operation.
9. **Record the label** of the credential. This comes after the stop, thus a stop that fails keeps the label of the tunnel that runs.
10. **Start.** Run `docker compose up -d` with the key in the environment of that process. No argument and no file of the tunnel directory holds the key.

The output names the credential, and the next line gives the reason when a rule other than the last one applied:

```
Using credential: credential-2 (3 available, 1 held by a running tunnel)
Kept credential-2, because the running tunnel vpn-gluetun already holds its key.
Reused credential-2, because the last start selected it.
The last start selected credential, but the running tunnel a-gluetun holds its key now. This start selected credential-2.
```

**A directory of an older version** holds its key in `.env` and names no 1Password item. A start gives no key through the environment, and it removes a `WIREGUARD_PRIVATE_KEY` of the shell from the environment of compose. Thus the tunnel starts with the key of the file. One line tells the user to run `generate` again. A directory with neither a record nor a key is refused.

### 4. The Dependencies of a Start

`start.sh` and `restart.sh` called only Docker before issue #540. They need more now:

- **`vpn-tunnel` on the `PATH`.** A script that does not find it names the install command and stops.
- **1Password, or a filled cache.** After the first read, the cache answers, and `op` does not run.

A restart of the Docker daemon needs neither. Docker keeps the key in the configuration of the container, and `restart: unless-stopped` starts the container again with that key.

### 5. Known Limitations

- **A plain `docker compose up`** in the tunnel directory gives an empty key to gluetun. The compose file says so in a comment.
- **Two directories with the same container prefix** write the same container name, so a start of one sees the tunnel of the other as its own and keeps its key. Docker refuses to run two containers of one name, so the two tunnels never run at the same time.
- **The lock covers one user on one computer.** A tunnel on a different computer, or of a different user with a different Docker daemon, is not visible.
- **The op-cache file still holds the keys.** It is the one copy on the disk that this tool writes. A key that changes in 1Password needs `vpn-tunnel invalidate`, because the cache has no expiry.
- **Docker must be running** for a start. A docker that is down, unreachable, or refuses the command is not read as "no containers are running".

## Testing

### op-cache library tests (pure, no external dependencies)

- Parse item JSON with single `credential` field -> returns one entry
- Parse item JSON with multiple `credential*` fields -> returns sorted entries
- Parse item JSON with no `credential` fields -> returns error
- Non-matching fields (`username`, `password`) are excluded

### vpn-tunnel unit tests (no docker, no 1Password)

- The selection: each rule of section 3, step 6, alone and against the next rule. The key of the own running tunnel beats the recorded label. A key that no credential holds gives way to the recorded label. A key that a container of this name and a container of another name both hold is not kept
- All credentials in use -> an error with the container names
- A label matches a whole label, never a prefix of one (`credential-2` does not select `credential-20`)
- The compose file pins the container name that the selection compares, and its key variable has an empty default
- The record: a label with a trailing space or a carriage return, an empty label, and the change of only the label line
- The line that gives the reason of the selection, and the text of the all-in-use error
- A container is found by its `WIREGUARD_PRIVATE_KEY`, whatever its image: one whose `docker ps` row shows a bare image ID, and one from a GHCR mirror, are found. A container without the variable, or with no environment, is skipped
- No running container means no `docker inspect`; otherwise one `docker inspect` reads every ID
- A line of the `docker inspect` answer that cannot be parsed is an error that names the line and does not show the key
- A failed `docker ps -q`, a failed `docker inspect`, and a docker that cannot be started each return an error, never an empty list
- A container removed between `docker ps` and `docker inspect` is skipped, for the lower-case and the capitalized error text. A second error line, or the error for an ID that `docker ps` did not list, stays an error

The selection logic (available keys and in-use keys -> selection) is a pure function. The detection takes an injected command runner for the same reason, so the docker failure paths are tested without a docker daemon.

### vpn-tunnel end-to-end tests

Each test in `src/vpn-tunnel/tests/integration/` starts the real binary in an empty environment, with a fake `op` and a fake `docker` first on `PATH`. The fake `docker` records the arguments, the working directory, and the key of each call.

- No file that `generate` writes into the tunnel directory holds a key, also in a directory of an older version
- `generate` runs on a computer with no docker
- The key reaches `compose up` through the environment only, and no argument of a docker call holds it
- Two directories that were generated before a start get different keys
- Two starts at the same time get different keys. A gate file holds the first `compose up` open, and no clock orders the two runs
- A second `up` keeps the key of the running tunnel, and a key that left 1Password gives way to a new one
- A restart that finds no key stops no tunnel
- A start refuses a record that it cannot use, and a `compose up` that fails stops the run
- `start.sh` and `restart.sh` start the tunnel through `vpn-tunnel`
- Each of the five scripts finds its own directory through a symlink, and a script that cannot find it does nothing
- The real `docker compose config` prints no warning, and it accepts the override file that `generate` prints. These two tests need the Docker CLI and no daemon. They are skipped where docker compose is not installed, but not on the Linux runner of CI
