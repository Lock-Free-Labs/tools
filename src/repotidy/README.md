# repotidy

- Runs `go mod tidy` in all directories containing go.mod files within a git repository.
  Automatically finds the repository root and cleans up Go module dependencies throughout the entire
  codebase. It skips each `node_modules` directory and each linked git worktree below the root of
  the repository.
- To install: `cargo install --git https://github.com/timmattison/tools repotidy`
