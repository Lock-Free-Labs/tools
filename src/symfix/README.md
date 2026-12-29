# symfix

- Recursively scans directories for broken symlinks and optionally repairs them. Can move a target from an old root
  to a new one, prepend a string to it, or remove a prefix from it. `--dry-run` prints every planned change and
  touches nothing. Useful after moving directories or restructuring a project.
- To install: `cargo install --git https://github.com/timmattison/tools symfix`

Recursively scans directories for broken symlinks and optionally repairs them by rewriting the symlink target.

A symlink holds its target as text, and the text says nothing about whether the target is there. A tree that moved, an
archive that unpacked somewhere else, or a checkout at a new prefix leaves links that name files which are not there.
`symfix` finds them, and repairs the ones you tell it how to repair.

## Basic Usage

```
symfix                                 # Scan the current directory for broken symlinks
symfix --dir /path/to/scan             # Scan a specific directory
symfix --from /old --to /new           # Repair the links into a tree that moved from /old to /new
symfix --prepend-to-fix ../            # Repair by prepending "../" to the target
symfix --remove-to-fix /old/path/      # Repair by removing the "/old/path/" prefix from the target
symfix --prepend-to-fix ../ --dry-run  # Print the plan and change nothing
```

## Options

- `-d, --dir <DIR>`: The directory to scan (default: the current directory)
- `--from <DIR>`: The directory that held a tree before it moved. It can be gone. Needs `--to`
- `--to <DIR>`: The directory that holds the tree now. Needs `--from`
- `--match-basename`: When a target is not at the same path under `--to`, use the one file there that has its name.
  Needs `--from` and `--to`
- `--prepend-to-fix <STRING>`: Put this string in front of a broken symlink target
- `--remove-to-fix <STRING>`: Take this string off the front of a broken symlink target
- `-n, --dry-run`: Print every planned change and touch nothing
- `--skip <NAME>`: Do not enter a directory with this name. Repeatable. The search of `--match-basename` obeys it too
- `-v, --verbose`: Write the debug lines to standard error
- `-h, --help`: Print the help
- `-V, --version`: Print the version

**The single-dash spellings are gone.** The Go version of this tool accepted `-dir` and `--dir` for the same flag.
The Rust version reads `-dir` as the short flag `-d` carrying the value `ir`, and then refuses the directory that
follows. Every flag now needs two dashes, except the short forms in the list above.

## Examples

Find every broken symlink in the current directory:

```
symfix
```

Find every broken symlink in a specific directory:

```
symfix --dir ~/projects/my-website
```

Repair the links into a tree that moved, and look at the plan first:

```
mv /srv/data /mnt/big/data
symfix --dir ~/projects --from /srv/data --to /mnt/big/data --dry-run
symfix --dir ~/projects --from /srv/data --to /mnt/big/data
```

Do the same for a tree that also got a new layout:

```
symfix --dir ~/projects --from /srv/data --to /mnt/big/data --match-basename
```

Repair broken symlinks by prepending a string to the target:

```
symfix --prepend-to-fix ../
```

Repair broken symlinks by removing a prefix from the target:

```
symfix --remove-to-fix /old/path/prefix/
```

Scan a specific directory and repair by prepending:

```
symfix --dir ~/projects/my-website --prepend-to-fix ..
```

See what a repair would do, and change nothing:

```
symfix --prepend-to-fix ../ --dry-run
```

Leave out the directories that hold no source:

```
symfix --skip node_modules --skip .git
```

Scan a directory, repair by prepending, and print the debug lines:

```
symfix --dir ~/projects/my-website --prepend-to-fix .. --verbose
```

## A tree that moved: `--from` and `--to`

This mode takes two directories and not two strings. For each broken link, `symfix` takes the part of the target that
comes after `--from`, and puts it below `--to`:

| `--from` | `--to` | The link in `/srv/links` holds | The repaired link holds |
| --- | --- | --- | --- |
| `/srv/old` | `/srv/new` | `/srv/old/sub/foo.txt` | `/srv/new/sub/foo.txt` |
| `/srv/old` | `/srv/new` | `../old/sub/foo.txt` | `../new/sub/foo.txt` |

- **`--to` must be a directory.** `--from` can be gone, because a tree that moved leaves nothing behind. If `--from`
  exists, it must be a directory. `symfix` checks both before the scan starts, and a bad root gives status 1.
- **A target that is not under `--from` is reported and left alone.** The check is on whole names, so `/srv/older` is
  not under `/srv/old`. It also knows each spelling of one directory, for example `/tmp` and `/private/tmp` on macOS.
- **A new target that does not exist leaves the link alone.** The report names the target that `symfix` looked for.
- **A new target that `symfix` cannot read leaves the link alone too**, for example because of a closed directory. The
  report gives the error, and `--match-basename` does not look for a different file.
- **A link to a link that is broken too can need a second run.** The broken link can be the new target itself, or a
  directory on the way to it. `symfix` cannot repair the first link until the second one works. The report names the
  second link, and `--match-basename` does not look for a different file.
- `--from`, `--to`, and `--match-basename` cannot be used with `--prepend-to-fix` or `--remove-to-fix`.

### A tree that also got a new layout: `--match-basename`

With `--match-basename`, `symfix` searches `--to` for a file that has the name of the target. It does this only when
there is nothing at the same path under `--to` and no broken link is on the way to it. A path below a file also counts
as nothing, for example when a directory of the old tree is a file in the new one.

**It repairs the link only when exactly one file has the name.** Names such as `index.ts` and `README.md` occur many
times in one tree, so a name alone does not say which file is the correct one. If two or more files have the name, the
report lists each of them, and the link does not change:

```
Broken symlink: /srv/links/index.ts -> /srv/old/ui/index.ts
Cannot fix, 2 files under --to have this name. Choose one by hand: /srv/links/index.ts -> /srv/old/ui/index.ts
  Candidate: /srv/new/admin/index.ts
  Candidate: /srv/new/shop/index.ts
```

The search looks at regular files only. A directory or a symlink with the name is not a candidate. If `symfix` cannot
read a directory under `--to`, that directory can hold a file with the name. Thus one match repairs nothing, and with no
match the report says that the search is not complete. Make the directory readable, or leave it out with `--skip`.

### The closing lines

A run with `--from` and `--to` accounts for each broken link:

```
Found 5 broken symlink(s).
Fixed 2 symlink(s).
Could not fix 1 symlink(s).
Left alone 2 symlink(s) whose target is not under --from.
```

When nothing could be fixed, the second line is `No symlinks could be fixed with the provided options.`

## How a repair works

`symfix` builds a new target, checks it, and writes it:

1. It builds the new target. `--from` and `--to` move the old target from one root to the other. `--prepend-to-fix`
   puts the string in front of the old target. `--remove-to-fix` takes the string off the front, and only when the
   old target starts with it and something is left after it.
2. It checks **the exact target that it will write**, as the new link will resolve it. A relative target resolves
   against the directory that holds the link. An absolute target resolves against the root.
3. It writes the new target **as it was built**. A relative target thus stays relative, and a tree you move again
   keeps working.

`--prepend-to-fix` is tried first. `--remove-to-fix` is tried only when the prepend did not repair the link.

The replacement is atomic. `symfix` makes the new link under a name of its own in the same directory and renames it
over the old one, so a run that is killed part way leaves either the old link or the new one, and never no link at all.

A dry run writes nothing, but it takes the repairs that it planned into account. A link that needs the repair of an
earlier link thus gets the same line as in the real run.

## What `symfix` will not repair

A link whose target cannot be resolved **for a reason that is not absence** is reported as an error and left alone.
A directory you cannot traverse and a loop of links that point at each other both land here. `symfix` does not
understand why such a link failed, so it cannot know that a rewrite would be an improvement, and rewriting one would
destroy a link that works for everybody who can read the directory.

A link whose whole target is the string `--remove-to-fix` names is left alone as well. That repair leaves no target
at all, and a link with no target names no file, so it repairs nothing. `symfix` refuses it because the write is the
end of the text: a symlink is the only place that holds its target, and a run that emptied one would take the name of
the missing file away from the user who has to go and find it.
