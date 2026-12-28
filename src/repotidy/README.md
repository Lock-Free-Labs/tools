# repotidy

- Runs `go mod tidy` in all directories containing go.mod files within a git repository.
  Automatically finds the repository root and cleans up Go module dependencies throughout the entire
  codebase. It skips each `node_modules` directory. It also skips each linked git worktree
  and each submodule below the root of the repository, and each path that a `.ignore` file names.
- To install: `cargo install --git https://github.com/timmattison/tools repotidy`
