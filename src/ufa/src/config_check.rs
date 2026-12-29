use crate::{
    config::{run_connection_test, Config, KeyStore},
    http,
    output::{self, OutputFormat, Report},
    resolve_credential, resolve_insecure, resolve_url, run_with_the_current_key, Credential,
    Secret,
};
use anyhow::Result;
use serde::Serialize;
use std::{fs, path::Path};
use tabled::{settings::Style, Table, Tabled};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum State {
    Passed,
    Problem,
    Warning,
    Skipped,
    NotConfigured,
}

#[derive(Debug, Serialize)]
struct Entry {
    check: String,
    result: State,
    source: String,
    detail: String,
    next_step: Option<String>,
}

#[derive(Debug, Serialize)]
struct CheckReport {
    entries: Vec<Entry>,
}

#[derive(Tabled)]
struct TextEntry {
    #[tabled(rename = "Check")]
    check: String,
    #[tabled(rename = "Result")]
    result: String,
    #[tabled(rename = "Source")]
    source: String,
    #[tabled(rename = "Detail")]
    detail: String,
    #[tabled(rename = "Next step")]
    next_step: String,
}

impl CheckReport {
    fn add(
        &mut self,
        check: &str,
        result: State,
        source: String,
        detail: &str,
        next: Option<&str>,
    ) {
        self.entries.push(Entry {
            check: check.into(),
            result,
            source,
            detail: detail.into(),
            next_step: next.map(str::to_owned),
        });
    }
    fn failed(&self) -> bool {
        self.entries
            .iter()
            .any(|entry| entry.result == State::Problem)
    }

    fn render(&self, format: OutputFormat) -> Result<String> {
        match format {
            OutputFormat::Json => output::render_output(self, format),
            OutputFormat::Table => {
                let entries = self
                    .entries
                    .iter()
                    .map(|entry| TextEntry {
                        check: entry.check.clone(),
                        result: serde_json::to_string(&entry.result)
                            .expect("a report result is serializable")
                            .trim_matches('\"')
                            .to_owned(),
                        source: entry.source.clone(),
                        detail: entry.detail.clone(),
                        next_step: entry.next_step.clone().unwrap_or_default(),
                    })
                    .collect::<Vec<_>>();
                Ok(Table::new(entries).with(Style::modern()).to_string())
            }
        }
    }
}

fn setting_source(flag: bool, env_name: &str, path: &Path) -> String {
    if flag {
        "command line".into()
    } else if std::env::var_os(env_name).is_some() {
        format!("environment ({env_name})")
    } else {
        format!("config file ({})", path.display())
    }
}

fn parse_unknowns(path: &Path, contents: &str, report: &mut CheckReport) -> Result<()> {
    let document = contents.parse::<toml_edit::DocumentMut>()?;
    let known = Config::field_names()?;
    let unknown: Vec<String> = document
        .iter()
        .map(|(key, _)| key.to_owned())
        .filter(|key| !known.contains(key))
        .collect();
    if unknown.is_empty() {
        report.add(
            "config file",
            State::Passed,
            path.display().to_string(),
            "Configuration file parsed successfully.",
            None,
        );
    } else {
        for key in unknown {
            report.add(
                "config file",
                State::Warning,
                path.display().to_string(),
                &format!("Unknown key '{key}'. Known keys are: {}.", known.join(", ")),
                Some("Remove the key or correct its spelling."),
            );
        }
    }
    Ok(())
}

pub(crate) async fn check(
    path: &Path,
    file: Option<&Config>,
    keys: &impl KeyStore,
    url_arg: Option<String>,
    api_arg: Option<Secret>,
    sm_arg: Option<Secret>,
    insecure_arg: Option<bool>,
    site_manager_origin: Option<&str>,
    format: OutputFormat,
) -> Result<(Report, bool)> {
    let mut report = CheckReport {
        entries: Vec::new(),
    };
    let contents = match fs::read_to_string(path) {
        Ok(contents) => Some(contents),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => {
            report.add(
                "config file",
                State::Problem,
                path.display().to_string(),
                "The configuration file cannot be read.",
                Some("Check its permissions and run ufa config check again."),
            );
            None
        }
    };
    if let Some(contents) = contents.as_deref() {
        if let Err(error) = Config::load_from(path) {
            let message = error.to_string();
            report.add(
                "config file",
                State::Problem,
                path.display().to_string(),
                &message,
                Some("Fix the TOML syntax and run ufa config check again."),
            );
            for name in [
                "controller URL",
                "controller key",
                "controller connection",
                "Site Manager key",
                "Site Manager connection",
            ] {
                report.add(
                    name,
                    State::Skipped,
                    "unavailable".into(),
                    "Skipped because the configuration file could not be parsed.",
                    Some("Fix the configuration file first."),
                );
            }
            let failed = report.failed();
            let output = report.render(format)?;
            return Ok((Report::of_document(output), failed));
        }
        parse_unknowns(path, contents, &mut report)?;
    } else {
        report.add(
            "config file",
            State::NotConfigured,
            path.display().to_string(),
            "No configuration file exists.",
            None,
        );
    }

    let empty = Config::default();
    let config = file.unwrap_or(&empty);
    let argv: Vec<String> = std::env::args().collect();
    let url_src = setting_source(
        argv.iter().any(|a| a == "--url" || a.starts_with("--url=")),
        "UNIFI_URL",
        path,
    );
    let key_src = setting_source(
        argv.iter()
            .any(|a| a == "--api-key" || a.starts_with("--api-key=")),
        "UNIFI_API_KEY",
        path,
    );
    let sm_src = setting_source(
        argv.iter()
            .any(|a| a == "--site-manager-api-key" || a.starts_with("--site-manager-api-key=")),
        "UNIFI_SITE_MANAGER_API_KEY",
        path,
    );
    let insecure =
        resolve_insecure(insecure_arg, Some(config), &mut std::io::sink()).unwrap_or(false);
    let url = resolve_url(url_arg, Some(config)).ok();
    let controller = url.is_some() || config.has_api_key() || api_arg.is_some();
    let site_manager = config.has_site_manager_key()
        || sm_arg
            .as_ref()
            .is_some_and(|key| !key.expose().trim().is_empty());

    if !controller {
        for (name, state, detail) in [
            (
                "controller URL",
                State::NotConfigured,
                "Controller is not configured.",
            ),
            (
                "controller key",
                State::NotConfigured,
                "Controller is not configured.",
            ),
            (
                "controller connection",
                State::Skipped,
                "Skipped because the controller is not configured.",
            ),
        ] {
            report.add(name, state, "none".into(), detail, None);
        }
    } else {
        match url.as_deref() {
            Some(value) => match url::Url::parse(value) {
                Ok(parsed) if matches!(parsed.scheme(), "http" | "https") && parsed.host_str().is_some() && !parsed.host_str().unwrap_or_default().eq_ignore_ascii_case("unifi.ui.com") => report.add("controller URL", State::Passed, url_src.clone(), "Controller URL is valid.", None),
                _ => report.add("controller URL", State::Problem, url_src.clone(), "Controller URL must be an http or https URL with a host and cannot be the UniFi cloud console URL.", Some("Set a local controller URL with --url or in config.toml.")),
            },
            None => report.add("controller URL", State::Problem, "none".into(), "Controller URL is missing while a controller key is configured.", Some("Set the controller URL with --url or in config.toml.")),
        }
        match resolve_credential(Credential::Controller, api_arg, Some(config), keys) {
            Ok(resolved) => {
                report.add(
                    "controller key",
                    State::Passed,
                    key_src.clone(),
                    "Controller key is available.",
                    None,
                );
                if let Some(value) = url
                    .as_deref()
                    .filter(|value| url::Url::parse(value).is_ok())
                {
                    let result = run_with_the_current_key(
                        Credential::Controller,
                        resolved,
                        keys,
                        &mut std::io::sink(),
                        |key| async move {
                            match run_connection_test(value, &key, insecure).await {
                                crate::config::ConnectionTest::Passed { .. } => Ok(()),
                                crate::config::ConnectionTest::Failed(error) => Err(error),
                            }
                        },
                    )
                    .await;
                    if result.is_ok() {
                        report.add(
                            "controller connection",
                            State::Passed,
                            key_src.clone(),
                            "Controller info request succeeded.",
                            None,
                        );
                    } else {
                        let code = result
                            .err()
                            .and_then(|error| http::answered_status(&error))
                            .map(|status| format!(" (HTTP {})", status.as_u16()))
                            .unwrap_or_default();
                        report.add(
                            "controller connection",
                            State::Problem,
                            key_src.clone(),
                            &format!("Controller info request failed{code}."),
                            Some("Check the controller URL, key permissions, and availability."),
                        );
                    }
                } else {
                    report.add(
                        "controller connection",
                        State::Skipped,
                        url_src.clone(),
                        "Skipped because the controller URL is invalid or missing.",
                        Some("Fix the controller URL first."),
                    );
                }
            }
            Err(_) => {
                report.add(
                    "controller key",
                    State::Problem,
                    key_src,
                    "Controller key is missing or cannot be read from its configured source.",
                    Some("Set --api-key or UNIFI_API_KEY, or correct op_path in config.toml."),
                );
                report.add(
                    "controller connection",
                    State::Skipped,
                    "controller key".into(),
                    "Skipped because the controller key is unavailable.",
                    Some("Set a usable controller key first."),
                );
            }
        }
    }

    if !site_manager {
        report.add(
            "Site Manager key",
            State::NotConfigured,
            "none".into(),
            "Site Manager is not configured.",
            None,
        );
        report.add(
            "Site Manager connection",
            State::Skipped,
            "none".into(),
            "Skipped because Site Manager is not configured.",
            None,
        );
    } else {
        match resolve_credential(Credential::SiteManager, sm_arg, Some(config), keys) {
            Ok(resolved) => {
                report.add(
                    "Site Manager key",
                    State::Passed,
                    sm_src.clone(),
                    "Site Manager key is available.",
                    None,
                );
                let result = run_with_the_current_key(
                    Credential::SiteManager,
                    resolved,
                    keys,
                    &mut std::io::sink(),
                    |key| async move {
                        let client = match site_manager_origin {
                            Some(origin) => crate::site_manager::SiteManagerClient::talking_to(
                                origin,
                                key.expose(),
                            ),
                            None => crate::site_manager::SiteManagerClient::new(key.expose())?,
                        };
                        client.get_hosts().await.map(|_| ())
                    },
                )
                .await;
                if result.is_ok() {
                    report.add(
                        "Site Manager connection",
                        State::Passed,
                        sm_src,
                        "Site Manager hosts request succeeded.",
                        None,
                    );
                } else {
                    let code = result
                        .err()
                        .and_then(|error| http::answered_status(&error))
                        .map(|status| format!(" (HTTP {})", status.as_u16()))
                        .unwrap_or_default();
                    report.add(
                        "Site Manager connection",
                        State::Problem,
                        sm_src,
                        &format!("Site Manager hosts request failed{code}."),
                        Some("Check the Site Manager key and API availability."),
                    );
                }
            }
            Err(_) => {
                report.add(
                    "Site Manager key",
                    State::Problem,
                    sm_src,
                    "Site Manager key is missing or cannot be read from its configured source.",
                    Some("Set UNIFI_SITE_MANAGER_API_KEY or correct sm_op_path in config.toml."),
                );
                report.add(
                    "Site Manager connection",
                    State::Skipped,
                    "Site Manager key".into(),
                    "Skipped because the Site Manager key is unavailable.",
                    Some("Set a usable Site Manager key first."),
                );
            }
        }
    }
    if !controller && !site_manager {
        report.add(
            "configuration",
            State::Problem,
            "none".into(),
            "No settings are configured.",
            Some("Run ufa config setup."),
        );
    }
    let failed = report.failed();
    Ok((Report::of_document(report.render(format)?), failed))
}

#[cfg(test)]
mod tests {
    use super::check;
    use crate::{
        config::Config,
        output::OutputFormat,
        test_server::{json_response, json_response_with_status, TestServer},
        test_vault::{TempConfigDir, TestVault},
    };

    fn config(url: Option<String>) -> Config {
        Config {
            url,
            api_key: Some("marked-controller-secret".into()),
            site_manager_api_key: Some("marked-cloud-secret".into()),
            ..Config::default()
        }
    }

    fn write_config(path: &std::path::Path, contents: &str) {
        std::fs::create_dir_all(path.parent().expect("a config path has a parent"))
            .expect("the temporary config directory must be creatable");
        std::fs::write(path, contents).expect("the temporary config file must be writable");
    }

    #[tokio::test]
    async fn both_services_are_checked_against_local_servers() {
        let controller =
            TestServer::replying(&json_response(r#"{"applicationVersion":"9.3.45"}"#)).await;
        let cloud = TestServer::replying(&json_response(
            r#"{"data":[],"httpStatusCode":200,"traceId":"local"}"#,
        ))
        .await;
        let temp = TempConfigDir::new("check-ok");
        let path = temp.config_file();
        write_config(
            &path,
            "url = \"https://controller.example\"\napi_key = \"marked-controller-secret\"\n",
        );
        let keys = TestVault::new("check-ok", &[], None);
        let config = config(Some(controller.origin().to_owned()));
        let (report, failed) = check(
            &path,
            Some(&config),
            &keys,
            None,
            None,
            None,
            None,
            Some(cloud.origin()),
            OutputFormat::Json,
        )
        .await
        .unwrap();
        assert!(!failed, "{}", report.document().unwrap());
        assert!(report.document().unwrap().contains("controller connection"));
        assert!(report
            .document()
            .unwrap()
            .contains("Site Manager connection"));
        assert!(!report
            .document()
            .unwrap()
            .contains("marked-controller-secret"));
        assert!(!report.document().unwrap().contains("marked-cloud-secret"));
        assert_eq!(
            std::fs::read(path).unwrap(),
            b"url = \"https://controller.example\"\napi_key = \"marked-controller-secret\"\n"
        );
    }

    #[tokio::test]
    async fn controller_only_configuration_checks_controller_and_skips_site_manager() {
        let controller =
            TestServer::replying(&json_response(r#"{"applicationVersion":"9.3.45"}"#)).await;
        let temp = TempConfigDir::new("check-controller-only");
        let path = temp.config_file();
        write_config(&path, "\n");
        let keys = TestVault::new("check-controller-only", &[], None);
        let config = Config {
            url: Some(controller.origin().to_owned()),
            api_key: Some("controller-only-secret".into()),
            ..Config::default()
        };

        let (report, failed) = check(
            &path,
            Some(&config),
            &keys,
            None,
            None,
            None,
            None,
            None,
            OutputFormat::Json,
        )
        .await
        .unwrap();
        let document = report.document().unwrap();
        assert!(!failed, "{document}");
        assert!(document.contains("Controller info request succeeded."));
        assert!(document.contains("Site Manager is not configured."));
        assert!(!document.contains("controller-only-secret"));
    }

    #[tokio::test]
    async fn site_manager_only_configuration_checks_site_manager_and_skips_controller() {
        let cloud = TestServer::replying(&json_response(
            r#"{"data":[],"httpStatusCode":200,"traceId":"local"}"#,
        ))
        .await;
        let temp = TempConfigDir::new("check-site-manager-only");
        let path = temp.config_file();
        write_config(&path, "\n");
        let keys = TestVault::new("check-site-manager-only", &[], None);
        let config = Config {
            site_manager_api_key: Some("site-manager-only-secret".into()),
            ..Config::default()
        };

        let (report, failed) = check(
            &path,
            Some(&config),
            &keys,
            None,
            None,
            None,
            None,
            Some(cloud.origin()),
            OutputFormat::Json,
        )
        .await
        .unwrap();
        let document = report.document().unwrap();
        assert!(!failed, "{document}");
        assert!(document.contains("Site Manager hosts request succeeded."));
        assert!(document.contains("Controller is not configured."));
        assert!(!document.contains("site-manager-only-secret"));
    }

    #[tokio::test]
    async fn reports_multiple_problems_without_secret_values() {
        let temp = TempConfigDir::new("check-errors");
        let path = temp.config_file();
        let text = "url = \"http://127.0.0.1:9\"\nop_pth = \"marked-op-secret\"\nsite_manager_api_key = \"marked-cloud-secret\"\n";
        write_config(&path, text);
        let keys = TestVault::new("check-errors", &[], None);
        let config = Config::load_from(&path).unwrap().unwrap();
        let (report, failed) = check(
            &path,
            Some(&config),
            &keys,
            None,
            None,
            None,
            None,
            Some("http://127.0.0.1:9"),
            OutputFormat::Json,
        )
        .await
        .unwrap();
        let document = report.document().unwrap();
        assert!(failed);
        assert!(document.contains("op_pth"));
        assert!(document.contains("marked-controller-secret") == false);
        assert!(!document.contains("url-password-marker"));
        assert!(document.contains("marked-op-secret") == false);
        assert!(document.contains("marked-cloud-secret") == false);
        assert!(document.contains("controller key"));
        assert_eq!(std::fs::read(path).unwrap(), text.as_bytes());
    }

    #[tokio::test]
    async fn controller_refusals_are_reported_without_server_body() {
        for status in ["401 Unauthorized", "403 Forbidden"] {
            let controller = TestServer::replying(&json_response_with_status(
                status,
                r#"{"message":"marked-response-secret"}"#,
            ))
            .await;
            let temp = TempConfigDir::new("check-refusal");
            let path = temp.config_file();
            write_config(&path, "url = \"http://127.0.0.1:9\"\n");
            let keys = TestVault::new("check-refusal", &[], None);
            let mut config = config(Some(controller.origin().to_owned()));
            config.site_manager_api_key = None;
            let (report, failed) = check(
                &path,
                Some(&config),
                &keys,
                None,
                None,
                None,
                None,
                None,
                OutputFormat::Json,
            )
            .await
            .unwrap();
            assert!(failed);
            let document = report.document().unwrap();
            assert!(document.contains(&status[..3]));
            assert!(!document.contains("marked-response-secret"));
        }
    }

    #[tokio::test]
    async fn no_settings_is_a_problem_and_only_warning_does_not_fail() {
        let temp = TempConfigDir::new("check-empty");
        let path = temp.config_file();
        let keys = TestVault::new("check-empty", &[], None);
        write_config(&path, "\n");
        let (report, failed) = check(
            &path,
            None,
            &keys,
            None,
            None,
            None,
            None,
            None,
            OutputFormat::Table,
        )
        .await
        .unwrap();
        assert!(failed);
        assert!(report
            .document()
            .unwrap()
            .contains("No settings are configured"));
        let controller =
            TestServer::replying(&json_response(r#"{"applicationVersion":"9.3.45"}"#)).await;
        write_config(&path, "op_pth = \"wrong\"\n");
        let (_, failed) = check(
            &path,
            Some(&Config {
                url: Some(controller.origin().to_owned()),
                api_key: Some("good-key".into()),
                ..Config::default()
            }),
            &keys,
            None,
            None,
            None,
            None,
            None,
            OutputFormat::Json,
        )
        .await
        .unwrap();
        assert!(!failed);
    }
}
