# vpn-tunnel

- Generates Docker-based VPN tunnels using gluetun + ProtonVPN + WireGuard. `generate` writes a
  directory with a `docker-compose.yml` and helper scripts. It supports a tunnel in one city, IP
  diversity over all US servers, and a prefix for the name of the container.
- To install: `cargo install --git https://github.com/timmattison/tools vpn-tunnel`

## Quick start

```bash
vpn-tunnel generate --output-dir ./vpn --container-prefix scraper
vpn-tunnel up --dir ./vpn       # or ./vpn/start.sh
vpn-tunnel status --dir ./vpn   # the containers, the credential, and the VPN IP
vpn-tunnel down --dir ./vpn     # or ./vpn/stop.sh
```

## The WireGuard key

The tunnel gets its key when it starts, and no file of the tunnel directory holds a key.

- **1Password holds the keys.** One item has a field `credential`, and more fields `credential-2`,
  `credential-3`, and so on. `--op-path` of `generate` names the item. The default is
  `op://Private/ProtonVPN WireGuard key`.
- **`generate` reads the item one time**, to find a bad `--op-path` early. It does not need Docker. It
  records the item and the name of the container in the `.env` file of the directory.
- **`up`, `restart`, `start.sh`, and `restart.sh` select the key.** They give it to `docker compose
  up` through the environment of that process. The first rule that applies selects the credential:
  1. The running tunnel of this directory keeps its key, while a credential in 1Password holds that
     key. Thus a second `up` does not create the container again.
  2. The credential of the last start, if no running tunnel holds its key.
  3. The first credential whose key no running tunnel holds.
- **If running tunnels hold all of the keys, the start stops.** The error names the tunnel that holds
  each credential. A start also stops when Docker cannot report the running containers.
- **One start at a time.** All starts of one user share a lock. A second start waits until the first
  tunnel runs, and then it sees the key of that tunnel.
- **Do not start the tunnel with a plain `docker compose up`.** The directory holds no key, thus the
  tunnel then gets an empty one. `down`, `ps`, and `logs` of compose need no key.

A start needs `vpn-tunnel` on the `PATH`, and it needs access to 1Password or a filled cache. After a
restart of the Docker daemon, the container starts again with the key that it had, and nothing reads
1Password.

## After a change in 1Password

`vpn-tunnel` keeps the credentials in one op-cache file for each user, with mode 600:

- **Linux:** `$XDG_CONFIG_HOME/vpn-tunnel/.op-cache.json`. If `XDG_CONFIG_HOME` is not set, the file is
  `~/.config/vpn-tunnel/.op-cache.json`.
- **macOS:** `~/Library/Application Support/vpn-tunnel/.op-cache.json`.

The cache has no expiry. After you add or change a credential, forget the cached copy, and start the
tunnel again:

```bash
vpn-tunnel invalidate           # or --op-path 'op://vault/item'
vpn-tunnel up --dir ./vpn
```

If the key of a running tunnel is not in 1Password any more, `up` and `restart` move the tunnel to a
new key. Compose then creates the container again.

## Routing a container through the VPN

`network_mode: "service:…"` finds only a service of the same compose project. Thus put the service
into the file `docker-compose.override.yml` in the tunnel directory. `generate` never writes that
file, and it prints this example with the name of your container:

```yaml
services:
  my-service:
    image: my-image
    network_mode: "service:scraper-gluetun"
    depends_on:
      scraper-gluetun:
        condition: service_healthy
```

`vpn-tunnel up` then starts the tunnel and the service.

## Directories of an older version

An older version wrote the key into the `.env` file of the directory. `up` starts such a directory with
that key, and it prints one line that tells you what to do. Run `vpn-tunnel generate` into the
directory again, with the same options, to remove the key.

The older version also kept the credentials in `.op-cache.json` at the root of the git repository
where `generate` ran. The first versions kept one key there under the path of its field. To remove
each copy, run these two commands in that repository:

```bash
op-cache invalidate 'op://vault/item'
op-cache invalidate 'op://vault/item/credential'   # the field that --op-path named
```
