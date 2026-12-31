# gitrdun (Rust Port)

A high-performance Rust port of the `gitrdun` tool for finding and summarizing recent Git commits across multiple repositories. Useful for finding what you've been working on recently across different projects.

## Overview

This is a complete Rust reimplementation of the original Go-based `gitrdun` tool. It recursively searches for Git repositories and finds recent commits within a specified time range, with optional AI-powered summaries using Ollama.

## Features

- **Fast Repository Scanning**: Multi-threaded directory traversal with skip lists for common non-repo directories
- **Flexible Date Parsing**: Natural language support ("7d", "monday", "2 weeks ago", etc.)
- **Lines of Code**: `--lines` counts the added and deleted rows of each commit, with the test code apart from the production code
- **Interactive Terminal UI**: Real-time progress display with statistics
- **Git Integration**: Full support for branch filtering, author filtering, and commit analysis
- **Ollama AI Summaries**: Generate intelligent summaries of repository work using local LLMs
- **Cross-platform**: Works on Windows, macOS, and Linux

## Installation

### From Source

```bash
cargo install --git https://github.com/timmattison/tools gitrdun
```

### Local Development

```bash
git clone https://github.com/timmattison/tools
cd tools/src/gitrdun
cargo build --release
```

## Usage

### Basic Examples

```bash
# Find commits from the last 24 hours (default)
gitrdun

# Find commits from the last 7 days
gitrdun --start 7d

# Find commits between specific dates
gitrdun --start monday --end friday

# Search all branches instead of just current
gitrdun --all

# Generate AI summaries with Ollama
gitrdun --ollama --ollama-model llama2:7b

# Search from a specific directory
gitrdun --root /path/to/projects

# Include nested repositories
gitrdun --find-nested

# Count the lines of code that Claude Code agents committed this week
gitrdun --lines --claude --start monday
```

### Advanced Usage

```bash
# Generate meta-summary across all repositories
gitrdun --meta-ollama --ollama-model gpt-oss

# Save results to file
gitrdun --output results.txt

# Show only summary without individual commits
gitrdun --summary-only

# Show Git operation statistics
gitrdun --stats

# Search specific paths
gitrdun path1 path2 path3
```

## Command Line Options

- `--start <START>`: Start of the search range (default: "24h"). See [Start of the Range](#start-of-the-range)
- `--end <END>`: End of the search range (default: the current time). See [End of the Range](#end-of-the-range)
- `--all`: Search all local branches instead of just current
- `--find-nested`: Also search inside each repository for more repositories. See [Which Repositories](#which-repositories)
- `--exclude-repo <GLOB>`: Leave out each repository whose directory name matches. It can come more than one time
- `--claude`: Only show commits with a `Co-Authored-By:` trailer that names Claude
- `--lines`: Report the lines of code of each repository and each day. See [Lines of Code](#lines-of-code)
- `--ollama`: Generate AI summaries using Ollama
- `--meta-ollama`: Generate cross-repository meta-summary
- `--ollama-model <MODEL>`: Ollama model to use (default: "gpt-oss")
- `--ollama-url <URL>`: Ollama API URL (default: "http://localhost:11434")
- `--output <FILE>`: Write results to file (default: a new file in the current directory, but no file with `--lines`)
- `--no-file`: Do not write the automatic file
- `--summary-only`: Show only repository names and commit counts
- `--stats`: Show Git operation performance statistics
- `--ignore-failures`: Leave out the list of the directories, repositories, and branches that cannot be read
- `--filter-user`: Only show commits from current Git user (default: true)
- `--keep-thinking`: Keep `<think>` tags in LLM output

## Start of the Range

`--start` takes these forms:

| Form | Example | The start |
| --- | --- | --- |
| A count and a unit | `30m`, `24h`, `7d`, `2w`, `2 weeks ago` | That long before the current time |
| Months or years | `3 months ago`, `last month` | 12:00 AM of the same day of that month |
| A day | `today`, `yesterday` | 12:00 AM of that day |
| A weekday | `monday` | 12:00 AM of the most recent such day. Today counts |
| A month | `february` | 12:00 AM of the first day of the most recent such month |
| A date | `2026-01-31`, `2026-01-31T14:30:00` | That time, or 12:00 AM if the date has no time |

A start in the future is an error, and so is a text that has none of these forms.

## End of the Range

`--end` takes these forms:

| Form | Example | The end |
| --- | --- | --- |
| A day or a week | `yesterday`, `last week` | 24 hours or 7 days before the current time |
| A count and a unit | `30m`, `24h`, `7d`, `2w`, `2 weeks ago` | That long before the current time |
| Months or years | `3 months ago`, `last month`, `last year` | 12:00 AM of the same day of that month |
| A weekday | `friday` | 12:00 AM of the next such day. Today does not count |
| A date | `2026-01-31`, `2026-01-31T14:30:00` | That time, or 12:00 AM if the date has no time |

A date with no time is 12:00 AM of that day, thus the commits of that day are not
in the range. A text that names no time is an error.

When the clocks go back, a clock time comes two times. `--start` takes the first
one, and `--end` takes the second one, thus the range holds the two.

The range cannot go into the first 26 hours of the year -9999 or the last 26 hours of
the year 9999, in UTC. A start or an end outside these limits is an error, and so is
an end whose text names a time after 10:00 PM on December 30, 9999. A commit whose
author time is outside these limits is not in the report.

## Which Repositories

The search looks for repositories below each path. When it finds one, it does not
go into that repository. With `--find-nested`, it also finds the repositories
inside, for example a submodule.

Below a search path, the search never goes into a directory with the name `.git`,
`.idea`, `.vscode`, `build`, `dist`, `node_modules`, or `vendor`, also with
`--find-nested`. To search one of them, give it as a path
(`gitrdun ~/code/app/vendor`).

A linked worktree is not a second repository. `gitrdun` shows the path of the main
worktree, and each commit comes one time, whatever the count of its branches and
its worktrees is. Without `--all`, the search reads the commits of the `HEAD` of
each worktree that it finds.

Two clones are two repositories, and their commits come two times. Leave out one
of them with `--exclude-repo`.

`--exclude-repo` compares its glob with the directory name of the main worktree:

```bash
gitrdun --exclude-repo '*-data-*' --exclude-repo old-clone
```

## Lines of Code

`--lines` replaces the list of the commits with a count of their rows:

```console
$ gitrdun --lines --claude --start monday ~/code
Repository  Commits    Code  Tests   Added  Deleted
---------------------------------------------------
beta             45  39,500     30  39,530   28,200
alpha           120   4,300  6,500  10,800    1,300
---------------------------------------------------
Total           165  43,800  6,530  50,330   29,500

Day         Commits    Code  Tests   Added  Deleted
---------------------------------------------------
Mon Dec 21       90   3,100  3,400   6,500      800
Tue Dec 22       75  40,700  3,130  43,830   28,700

Large commits (more than 10,000 added rows):
    beta 1a2b3c4d5  +38,000  style: format each file
Not counted:
    12 squash commits, because their branch still exists
     3 squash commits with no Claude trailer, +640 rows, because their branch is gone
```

- The first table has the largest `Added` at the top.
- The second table shows only if the range holds more than one day. The day of a
  commit is the local day of its author time.
- `--lines` writes a file only with `--output`.
- `--lines` does not work with `--ollama` or with `--meta-ollama`.

### Which Commits Count

- Only your commits count: the author has the `user.email` of your git
  configuration.
- `--lines` reads each local branch and each remote-tracking branch, thus it
  implies `--all`.
- A commit with two or more parents does not count.
- With `--claude`, only a commit with a `Co-Authored-By:` trailer that names Claude
  counts: the first word of the name is `Claude`, in any case. A person with that
  first name counts too.
- A squash commit repeats the commits of its branch, thus only one of the two
  counts. If the branch still exists, locally or as a remote-tracking branch, its
  commits count. If the branch is gone, the squash commit counts. With `--claude`,
  that squash commit also needs the trailer.

A squash commit is a commit that GitHub made (the committer is
`noreply@github.com`) and whose message has a line `Branch: <name>`. The footer
tells how many squash commits do not count.

### Which Rows Count

- The unit is the row of `git log --numstat`: an added row or a deleted row. Blank
  rows and comment rows count too. A changed row is one deleted row and one added
  row.
- A moved file counts only its changed rows.
- A file counts if [`cdva`](../cdva/README.md) knows its language, but Markdown,
  JSON, YAML, TOML, INI and XML do not count. Thus a lock file does not count.
- A binary file, a symbolic link and a submodule count nothing.
- `Tests` holds the added rows that are test code by the rules of `cdva`. `Code`
  holds all of the other added rows. The two together are `Added`.
- `Deleted` is not divided.

### Limits

- The report is a gross count. A row that an agent writes again in a later commit
  counts again.
- Work that is not committed does not count. A commit that is on no branch counts
  only if the `HEAD` of a worktree that the search finds holds it in its history.
- A rebased copy on a second branch has a different SHA, thus it counts again.
- When a squash commit counts in place of its branch, its day is the day of the
  merge.
- One commit does not show the whole tree. Thus a test file that only a
  `#[cfg(test)] mod name;` in a different file declares counts as code, unless a
  glob of `cdva` matches it.
- The oldest commit of a shallow clone counts each file of its tree.
- A format run or a data import is not written code, and one of them can be most of
  the total. The footer thus names each commit with more than 10,000 added rows.
- A commit that adds many thousands of files takes a long time to count. Leave out
  a repository of data with `--exclude-repo`.
- `gitrdun` reads git through `libgit2`, whose estimate of similar files is not the
  estimate of `git`. If a moved file keeps only about half of its text, one of the
  two can find the move and the other not. In 72 commits of this repository, the
  counts of 71 commits were equal to `git log --numstat -M`. In the last one, such a
  file made a difference of 132 rows.

## Dependencies

- **Git**: Git must be installed and configured
- **Ollama** (optional): For AI summary generation

## Architecture

### Core Modules

- **CLI**: Command-line interface using `clap`
- **Git**: Repository operations using `git2`
- **Lines**: The report of `--lines`, with the rules of `cdva` for the test code
- **UI**: Terminal interface using `ratatui` and `crossterm`
- **Date**: Flexible date parsing with `jiff` and `interim`
- **Ollama**: AI integration using `reqwest` and `tokio`
- **Stats**: Performance monitoring and statistics

### Performance Features

- **Parallel Processing**: Multi-threaded repository scanning
- **Smart Filtering**: Skip common non-repository directories
- **Efficient Git Operations**: Direct libgit2 integration
- **Memory Management**: Streaming and chunked processing for large datasets

## Testing

```bash
# Run all tests
cargo test

# Run with verbose output
cargo test -- --nocapture

# Run specific test module
cargo test cli_tests
```

## Contributing

1. Fork the repository
2. Create a feature branch
3. Add tests for new functionality
4. Ensure all tests pass: `cargo test`
5. Submit a pull request

## License

Same as the parent project.

## Comparison with Go Version

### Advantages of Rust Port

- **Performance**: Faster execution due to zero-cost abstractions
- **Memory Safety**: Eliminates memory leaks and data races
- **Better Error Handling**: Comprehensive `Result<T, E>` error propagation
- **Modern Dependencies**: Latest crate ecosystem for Git, HTTP, and UI
- **Type Safety**: Compile-time guarantees for correctness

### Feature Parity

- ✅ All command-line options supported
- ✅ Full Git repository scanning functionality
- ✅ Date parsing with natural language support
- ✅ Ollama AI integration
- ✅ Interactive terminal UI
- ✅ Statistics tracking
- ✅ Cross-platform support

## Performance Notes

The Rust version is optimized for performance:

- Repository scanning is parallelized across CPU cores
- Git operations use efficient libgit2 bindings
- Terminal UI updates are throttled to prevent excessive redraws
- Memory usage is minimized through streaming and early filtering
