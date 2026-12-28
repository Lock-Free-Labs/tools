# nodeup

- Updates npm/pnpm/yarn packages in all directories with package.json. Intelligently detects which
  package manager to use based on lock files. Supports `--latest` flag for major version updates,
  `--npm`/`--pnpm` to force a specific package manager, and `--no-root` to start from current
  directory. It skips each `node_modules` directory. It also skips each linked git
  worktree and each submodule below the start directory, and each path that a `.ignore` file names.
- To install: `cargo install --git https://github.com/timmattison/tools nodeup`
