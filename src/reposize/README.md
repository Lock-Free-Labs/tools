# reposize

- Calculates and displays the total size of a git repository in human-readable format. Shows the
  total byte count with thousands separators based on your locale. The total does not include
  `node_modules` directories, linked git worktrees and submodules below the root, or hidden files
  and directories (for example `.git`). It also does not include files that git ignores, or files
  that a `.ignore` file names.
- To install: `cargo install --git https://github.com/timmattison/tools reposize`
