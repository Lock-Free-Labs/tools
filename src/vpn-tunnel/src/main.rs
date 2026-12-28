mod cities;
mod compose;
mod credential;
mod generator;
mod record;
mod start;
mod user_dir;

use anyhow::{anyhow, bail, Context, Result};
use buildinfo::version_string;
use clap::{Parser, Subcommand};
use colored::Colorize;
use op_cache::OpPath;
use record::TunnelRecord;
use std::io::Write;
use std::path::{Path, PathBuf};
use user_dir::UserDirectory;

const DEFAULT_OP_PATH: &str = "op://Private/ProtonVPN WireGuard key";
const DEFAULT_GLUETUN_VERSION: &str = "v3.40";
const DEFAULT_CONTAINER_PREFIX: &str = "vpn";

#[derive(Parser)]
#[command(
    name = "vpn-tunnel",
    about = "Docker-based VPN tunnel using gluetun + ProtonVPN + WireGuard",
    version = version_string!()
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Generate docker-compose.yml and helper scripts
    Generate {
        /// Output directory for generated files
        #[arg(long, default_value = "./vpn")]
        output_dir: PathBuf,

        /// ProtonVPN city (omit for IP diversity across all US servers)
        #[arg(long)]
        city: Option<String>,

        /// Container name prefix
        #[arg(long, default_value = DEFAULT_CONTAINER_PREFIX)]
        container_prefix: String,

        /// 1Password item that holds the WireGuard credentials in fields named
        /// credential, credential-2, and so on (op://vault/item)
        #[arg(long, default_value = DEFAULT_OP_PATH)]
        op_path: String,

        /// Gluetun image tag
        #[arg(long, default_value = DEFAULT_GLUETUN_VERSION)]
        gluetun_version: String,

        /// Additional ports to expose (e.g., "8080:8080,9515:9515")
        #[arg(long)]
        extra_ports: Option<String>,

        /// List available ProtonVPN cities and exit
        #[arg(long)]
        list_cities: bool,
    },
    /// Select a free WireGuard key and start the VPN tunnel
    Up {
        /// Directory containing docker-compose.yml
        #[arg(long, default_value = "./vpn")]
        dir: PathBuf,
    },
    /// Stop the VPN tunnel (docker compose down)
    Down {
        /// Directory containing docker-compose.yml
        #[arg(long, default_value = "./vpn")]
        dir: PathBuf,
    },
    /// View VPN tunnel logs
    Logs {
        /// Directory containing docker-compose.yml
        #[arg(long, default_value = "./vpn")]
        dir: PathBuf,
    },
    /// Show VPN tunnel status and IP
    Status {
        /// Directory containing docker-compose.yml
        #[arg(long, default_value = "./vpn")]
        dir: PathBuf,
    },
    /// Stop the VPN tunnel, then start it as `up` does
    Restart {
        /// Directory containing docker-compose.yml
        #[arg(long, default_value = "./vpn")]
        dir: PathBuf,
    },
    /// Forget the cached WireGuard credentials of a 1Password item
    ///
    /// Run this after you add or change a credential in 1Password. The next start
    /// of a tunnel then reads the item again.
    Invalidate {
        /// 1Password item whose cached credentials to forget (op://vault/item)
        #[arg(long, default_value = DEFAULT_OP_PATH)]
        op_path: String,
    },
}

fn main() {
    let cli = Cli::parse();

    if let Err(e) = run(cli) {
        eprintln!("{} {e:#}", "error:".red().bold());
        std::process::exit(1);
    }
}

fn run(cli: Cli) -> Result<()> {
    match cli.command {
        Commands::Generate {
            output_dir,
            city,
            container_prefix,
            op_path,
            gluetun_version,
            extra_ports,
            list_cities,
        } => {
            if list_cities {
                println!("Available ProtonVPN cities (gluetun-supported):\n");
                for city in cities::PROTONVPN_US_CITIES {
                    println!("  {city}");
                }
                return Ok(());
            }

            // Validate city if provided
            if let Some(ref city_name) = city {
                if !cities::is_valid_city(city_name) {
                    let suggestions = cities::suggest_cities(city_name);
                    let mut msg =
                        format!("unknown ProtonVPN city: \"{city_name}\"\n\nAvailable cities:");
                    for c in cities::PROTONVPN_US_CITIES {
                        msg.push_str(&format!("\n  {c}"));
                    }
                    if !suggestions.is_empty() {
                        msg.push_str("\n\nDid you mean:");
                        for s in suggestions {
                            msg.push_str(&format!("\n  {s}"));
                        }
                    }
                    bail!("{msg}");
                }
            }

            // Read the item now, so that a bad `--op-path` stops this command
            // and not the first start of the tunnel. This read fills the op-cache
            // file of the user. No file of the tunnel directory gets a key.
            let item = item_path(&op_path)?;
            let cache = UserDirectory::find()?.op_cache();
            let credentials = credential::read_credentials(
                &cache,
                &item,
                "Or name a different item with --op-path.",
            )?;

            let record = TunnelRecord {
                op_path: item,
                container: generator::gluetun_container_name(&container_prefix),
                // The tunnel of this directory can run, and this label then
                // names its credential.
                credential_field: record::credential_field(&output_dir),
            };

            let extra_port_list: Vec<String> = extra_ports
                .map(|p| p.split(',').map(|s| s.trim().to_string()).collect())
                .unwrap_or_default();

            generator::generate(
                &output_dir,
                city.as_deref(),
                &gluetun_version,
                &record,
                &extra_port_list,
            )?;

            println!(
                "\n{} Generated VPN tunnel in {}",
                "done:".green().bold(),
                output_dir.display()
            );
            println!(
                "Credentials in {}: {}",
                record.op_path.to_string().cyan(),
                credentials.len()
            );
            println!(
                "No file in {} holds a key. The tunnel gets a free one when it starts.",
                output_dir.display()
            );
            println!(
                "The cache of vpn-tunnel holds the keys, and only you can read it: {}",
                cache.cache_path().display()
            );
            println!("\nNext steps:");
            let quoted_dir = shellquote::shell_quote(&output_dir.display().to_string());
            println!("  cd {quoted_dir} && ./start.sh");
            println!("  ./status.sh          # check VPN IP");
            println!("  ./logs.sh            # view logs");
            println!("  ./stop.sh            # tear down");
            println!(
                "\nTo route a container through the VPN, put its service into {}:",
                output_dir.join(generator::OVERRIDE_FILE).display()
            );
            for line in generator::override_example(&record.container).lines() {
                println!("  {line}");
            }
            println!(
                "Then start the tunnel and that service with: vpn-tunnel up --dir {quoted_dir}"
            );
        }
        Commands::Up { dir } => {
            ensure_compose_exists(&dir)?;
            println!("{}", "Starting VPN tunnel...".blue());
            start::up(&dir)?;
            println!("{}", "Waiting for VPN to become healthy...".blue());
            wait_for_healthy(&dir)?;
            show_vpn_ip(&dir)?;
        }
        Commands::Down { dir } => {
            ensure_compose_exists(&dir)?;
            compose::run(&dir, &["down"])?;
            println!("{}", "VPN tunnel stopped.".green());
        }
        Commands::Logs { dir } => {
            ensure_compose_exists(&dir)?;
            compose::run(&dir, &["logs", "-f"])?;
        }
        Commands::Status { dir } => {
            ensure_compose_exists(&dir)?;
            compose::run(&dir, &["ps"])?;
            if let Some(field) = record::credential_field(&dir) {
                println!("Credential: {}", field.cyan());
            }
            show_vpn_ip(&dir)?;
        }
        Commands::Restart { dir } => {
            ensure_compose_exists(&dir)?;
            println!("{}", "Restarting VPN tunnel...".blue());
            start::restart(&dir)?;
            println!("{}", "Waiting for VPN to become healthy...".blue());
            wait_for_healthy(&dir)?;
            show_vpn_ip(&dir)?;
        }
        Commands::Invalidate { op_path } => {
            let item = item_path(&op_path)?;
            UserDirectory::find()?
                .op_cache()
                .invalidate(&item)
                .map_err(|e| anyhow::anyhow!("{e}"))?;
            println!("Forgot the cached credentials of {item}.");
            println!("The next start of a tunnel reads them from 1Password.");
        }
    }

    Ok(())
}

/// The 1Password item that the value of `--op-path` names.
///
/// # Errors
///
/// Returns an error when the value is not a 1Password path, and when it names a
/// field of an item or only a vault.
fn item_path(op_path: &str) -> Result<OpPath> {
    let item = OpPath::new(op_path.trim()).map_err(|error| anyhow!("{error}"))?;
    if item.vault_and_item().is_none() {
        bail!(
            "{item} is not the path of a 1Password item\n\
             Give a path of the form op://vault/item, with no field."
        );
    }
    Ok(item)
}

fn ensure_compose_exists(dir: &Path) -> Result<()> {
    let compose_file = dir.join("docker-compose.yml");
    if !compose_file.exists() {
        bail!(
            "no docker-compose.yml found in {}\nRun 'vpn-tunnel generate' first.",
            dir.display()
        );
    }
    Ok(())
}

/// The name of the gluetun container of the tunnel in `dir`.
///
/// The record of the directory names it. A directory of an older version has no
/// such record. For that directory, the name is the first container of the
/// compose project whose name holds the word `gluetun`.
fn gluetun_container(dir: &Path) -> Result<String> {
    if let Some(name) = record::container(dir) {
        return Ok(name);
    }
    let output = childenv::command("docker")
        .args(["compose", "ps", "--format", "{{.Name}}"])
        .current_dir(dir)
        .output()
        .context("failed to list containers")?;
    let containers = String::from_utf8_lossy(&output.stdout);
    Ok(containers
        .lines()
        .find(|line| line.contains("gluetun"))
        .unwrap_or("gluetun")
        .to_string())
}

fn wait_for_healthy(dir: &Path) -> Result<()> {
    let gluetun_name = gluetun_container(dir)?;

    for i in 0..30 {
        let health = childenv::command("docker")
            .args([
                "inspect",
                "--format",
                "{{.State.Health.Status}}",
                &gluetun_name,
            ])
            .output();

        if let Ok(out) = health {
            let status = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if status == "healthy" {
                eprintln!();
                println!("{}", "VPN is healthy!".green().bold());
                return Ok(());
            }
        }

        if i < 29 {
            eprint!(".");
            std::io::stderr().flush().ok();
            std::thread::sleep(std::time::Duration::from_secs(3));
        }
    }
    eprintln!();
    bail!(
        "VPN failed to become healthy within 90s\nCheck the logs with: vpn-tunnel logs --dir {}",
        shellquote::shell_quote(&dir.display().to_string())
    );
}

fn show_vpn_ip(dir: &Path) -> Result<()> {
    let gluetun_name = gluetun_container(dir)?;

    let ip_output = childenv::command("docker")
        .args(["exec", &gluetun_name, "wget", "-qO-", "icanhazip.com"])
        .output();

    match ip_output {
        Ok(out) if out.status.success() => {
            let ip = String::from_utf8_lossy(&out.stdout).trim().to_string();
            println!("VPN IP: {}", ip.cyan().bold());
        }
        _ => {
            eprintln!(
                "{}",
                "Could not determine VPN IP (container may not be running)".yellow()
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_op_path_help_names_an_item_and_its_credential_fields() {
        use clap::CommandFactory;
        let cli = Cli::command();
        let help = cli
            .find_subcommand("generate")
            .and_then(|generate| generate.get_arguments().find(|a| a.get_id() == "op_path"))
            .and_then(clap::Arg::get_help)
            .map(ToString::to_string)
            .unwrap_or_default();
        assert!(help.contains("op://vault/item"), "help: {help}");
        assert!(help.contains("credential-2"), "help: {help}");
    }
}
