# polish

- Polishes Rust dependencies in a git repository. Automatically finds all Cargo.toml files and
  updates dependencies. Supports `--latest` flag to use cargo-edit's `cargo upgrade` for latest
  versions (requires cargo-edit installed), otherwise uses standard `cargo update`. It skips each
  `node_modules` directory and each linked git worktree below the root of the repository.
- To install: `cargo install --git https://github.com/timmattison/tools polish`
