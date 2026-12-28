# polish

- Polishes Rust dependencies in a git repository. Automatically finds all Cargo.toml files and
  updates dependencies. Supports `--latest` flag to use cargo-edit's `cargo upgrade` for latest
  versions (requires cargo-edit installed), otherwise uses standard `cargo update`. It skips each
  `node_modules` directory. It also skips each linked git worktree and each submodule
  below the root of the repository, and each path that a `.ignore` file names.
- To install: `cargo install --git https://github.com/timmattison/tools polish`
