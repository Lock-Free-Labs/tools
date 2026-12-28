# reposize

- Calculates and displays the total size of a git repository in human-readable format. Shows the
  total byte count with thousands separators based on your locale. The total does not include
  `node_modules` directories, linked git worktrees below the root, hidden files and directories (for
  example `.git`), or files that git ignores.
- To install: `cargo install --git https://github.com/timmattison/tools reposize`
