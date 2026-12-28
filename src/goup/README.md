# goup

- Updates Go dependencies in a git repository. Automatically finds all go.mod files and updates
  dependencies. Supports `--update` flag to use `go get -u all` for latest versions, otherwise uses
  `go mod tidy` for cleanup. It skips each `node_modules` directory. It also skips each linked git
  worktree and each submodule below the root of the repository, and each path that a `.ignore` file
  names.
- To install: `cargo install --git https://github.com/timmattison/tools goup`
