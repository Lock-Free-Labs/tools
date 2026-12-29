use buildinfo::version_string;
use clap::Parser;
use globset::Glob;
use std::path::PathBuf;

#[derive(Parser, Debug, Clone)]
#[command(
    name = "gitrdun",
    author = "Tim Mattison",
    about = "Find and summarize recent git commits across multiple repositories",
    version = version_string!(),
    long_about = "gitrdun recursively searches for Git repositories and finds recent commits within a specified time range. It can optionally generate AI-powered summaries using Ollama.",
    after_help = "Examples:
  gitrdun                                    # Find commits from the last 24 hours (saves to auto file)
  gitrdun --start 7d                         # Find commits from the last 7 days (saves to auto file)
  gitrdun --start monday --end friday        # Find commits between Monday and Friday
  gitrdun --lines --claude --start monday    # Count the lines of code that Claude Code agents committed this week
  gitrdun --ollama --ollama-model llama2:7b  # Generate summaries with Ollama
  gitrdun --no-file                          # Display results only, don't save to file
  gitrdun --output custom.txt                # Save to custom filename instead of auto"
)]
pub struct Args {
    /// How far back to start looking for commits (e.g. 24h, 7d, 2w, 'today', 'monday', 'last month', 'february', '2026-01-31')
    #[arg(long, default_value = "24h")]
    pub start: String,

    /// When to stop looking for commits (e.g. 'yesterday', 'last week', 'last month', '2 weeks ago', 'friday', '2026-01-31')
    #[arg(long)]
    pub end: Option<String>,

    /// Leave out the list of the directories, repositories, and branches that cannot be read
    #[arg(long = "ignore-failures")]
    pub ignore_failures: bool,

    /// Only show repository names and commit counts
    #[arg(long = "summary-only")]
    pub summary_only: bool,

    /// Look for nested git repositories inside other git repositories
    #[arg(long = "find-nested")]
    pub find_nested: bool,

    /// Show git operation statistics
    #[arg(long)]
    pub stats: bool,

    /// Search all branches, not just the current branch
    #[arg(long)]
    pub all: bool,

    /// Report the added and deleted lines of code for each repository and each day (implies --all)
    #[arg(long, conflicts_with_all = ["ollama", "meta_ollama"])]
    pub lines: bool,

    /// Only show commits with a Co-Authored-By trailer that names Claude
    #[arg(long)]
    pub claude: bool,

    /// Leave out each repository whose directory name matches (can come more than one time)
    #[arg(long = "exclude-repo", value_name = "GLOB")]
    pub exclude_repo: Vec<Glob>,

    /// Use Ollama to generate summaries of work done in each repository
    #[arg(long)]
    pub ollama: bool,

    /// Generate a meta-summary across all repositories (implies --ollama)
    #[arg(long = "meta-ollama")]
    pub meta_ollama: bool,

    /// Ollama model to use for summaries
    #[arg(long = "ollama-model", default_value = "gpt-oss")]
    pub ollama_model: String,

    /// URL for Ollama API
    #[arg(long = "ollama-url", default_value = "http://localhost:11434")]
    pub ollama_url: String,

    /// Root directory to start scanning from (overrides positional arguments)
    #[arg(long)]
    pub root: Option<PathBuf>,

    /// Custom file to write results to (default: auto-generated filename, but no file with --lines)
    #[arg(long)]
    pub output: Option<PathBuf>,

    /// Disable automatic file saving (results are saved by default, but not with --lines)
    #[arg(long = "no-file")]
    pub no_file: bool,

    /// Only show commits authored by the current git user
    #[arg(long = "filter-user", default_value = "true")]
    pub filter_user: bool,

    /// Keep text between <think> and </think> tags in LLM output
    #[arg(long = "keep-thinking")]
    pub keep_thinking: bool,

    /// Search paths (if not using --root)
    #[arg(value_name = "PATH")]
    pub paths: Vec<PathBuf>,
}

impl Default for Args {
    fn default() -> Self {
        Self {
            start: "24h".to_string(),
            end: None,
            ignore_failures: false,
            summary_only: false,
            find_nested: false,
            stats: false,
            all: false,
            lines: false,
            claude: false,
            exclude_repo: Vec::new(),
            ollama: false,
            meta_ollama: false,
            ollama_model: "gpt-oss".to_string(),
            ollama_url: "http://localhost:11434".to_string(),
            root: None,
            output: None,
            no_file: false,
            filter_user: true,
            keep_thinking: false,
            paths: Vec::new(),
        }
    }
}
