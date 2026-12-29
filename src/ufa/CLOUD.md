# UniFi Cloud Console Support

The `ufa` tool now supports discovering and working with UniFi cloud-hosted consoles through the UniFi Site Manager API.

## Understanding Console IDs

The hexadecimal string in UniFi cloud URLs (e.g., `70A741667C3000000000066DC7C00000000006BABC5A000000006289D202:1320847833`) is a unique Console/Host ID used by UniFi's Site Manager to identify specific UniFi consoles in the cloud.

URL format: `https://unifi.ui.com/consoles/[CONSOLE_ID]/network/default/dashboard`

## Setup

### Option 1: Interactive Setup
```bash
# Full setup including cloud credentials
ufa config setup

# Or just cloud credentials
ufa config cloud
```

Both commands first ask how you want to give the credential:

1. **A 1Password reference** (recommended), for example
   `op://Private/ufa/site manager key`. It shows on the screen while you type
   it, so you can see a typing error. If the answer is not a reference to a
   field, setup refuses it and asks again.
2. **The key itself.** It does not show on the screen while you paste it.
3. **Skip.** The current credential stays. An empty answer also skips.

With a reference, the key stays in 1Password and out of the config
file, and `ufa` reads it on demand through `op-cache`. `op-cache` keeps a
plaintext copy of the key in `.op-cache.json` beside the config file, at mode
`0600` on Unix — see [README.md](./README.md#1password-storage-recommended).

### Option 2: Environment Variables
```bash
export UNIFI_SITE_MANAGER_API_KEY="your-site-manager-api-key"
```

### Option 3: Configuration File — 1Password reference (recommended)
Store the key in 1Password and point the config file at it:
```toml
sm_op_path = "op://Private/ufa/site manager key"
```

### Option 4: Configuration File — plaintext

Setup writes this field when you paste a key that is not a 1Password reference.

```toml
site_manager_api_key = "your-site-manager-api-key"
```

> **Security caveat:** this writes the key in cleartext to the config file. That
> file sits in a different place on each platform — `ufa config path` prints the
> one you have, and the table in [README.md](./README.md#the-config-file) gives
> all three. On Unix `ufa` restricts the file to mode `0600` (owner-only)
> whenever it saves it, and on Windows the file takes the per-user ACL of
> `%APPDATA%`. The key is still readable by anything that runs as you, and by
> anyone who can read your backups. Setup writes it only for a key that you
> paste — prefer `sm_op_path`.

`sm_op_path` takes precedence over `site_manager_api_key`. If the reference is
set but cannot be read, `ufa` reports that failure instead of silently falling
back to the plaintext key.

## Do a Check of the Site Manager Key

```bash
ufa config check
```

The command gets the key from the source that `ufa cloud` uses, sends it to the Site Manager API,
and reports the result as `Site Manager key` and `Site Manager connection`. If there is a problem,
the report gives the next step, and the exit status is 1. The report never shows the key. It also
does a check of the controller, when one is configured — see
[README.md](./README.md#ufa-config-check).

## Getting Your Site Manager API Key

1. Go to [unifi.ui.com](https://unifi.ui.com)
2. Sign in with your Ubiquiti account
3. Navigate to the API section from the left navigation bar
4. Generate a new API key
5. Copy and store the key securely (it's only shown once)

## Cloud Commands

### List All Cloud Consoles
```bash
# List all your cloud-managed consoles
ufa cloud hosts

# With custom output format
ufa cloud hosts --output json

# Sorted by a column of the table
ufa cloud hosts --sort name
```

### Get Console Details
```bash
# Get details for a specific console
ufa cloud host "70A741667C3000000000066DC7C00000000006BABC5A000000006289D202:1320847833"
```

## Example Output

[USAGE-EXAMPLES.md](./USAGE-EXAMPLES.md#list-all-your-cloud-consoles) holds the listing that
`ufa cloud hosts` prints, with the columns and the time format the code produces. One sample of
that table is enough. A second copy here drifted away from the code and away from the first copy,
and nothing said so.

## Integration with Regular Commands

Currently, the cloud console URLs cannot be used directly with regular `ufa` commands. You need to use the local IP address of your controller for API operations:

```bash
# This won't work yet:
ufa --url "https://unifi.ui.com/consoles/ABC123/..." devices list

# Use this instead:
ufa --url "https://192.168.1.1" devices list
```

Future versions may support automatic resolution of cloud console URLs to their local API endpoints.