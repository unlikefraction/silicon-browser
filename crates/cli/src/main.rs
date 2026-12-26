mod relay;
mod runtime;
mod state;

use std::io::{self, IsTerminal, Write};
use std::process::ExitCode;

use chrono::NaiveDate;
use clap::{Args, Parser, Subcommand};
use silicon_browser::shared::endpoints::{BROWSER_BACKEND_URL, BROWSER_BACKEND_URL_VAR, BROWSER_URL, refuse_renamed};
use silicon_browser::shared::*;
use silicon_browser::{Auth, Client, Error};

use crate::state::{Settings, State, default_home, refresh_lock};

const REMOTE_HELP: &str = r#"Remote browser — use this for interaction-heavy work.

  browser profile ls
  browser session new {profileid} --name "..." --description "..." --ttl 30m
  # or: browser session new --incognito --name "..." --description "..." --ttl 15m
  browser run --help

Profiles keep one identity and one fixed proxy location. Incognito sessions have neither."#;

const DISCOVERY_HELP: &str = r#"Search & fetch — use this for read-heavy work. It needs no profile or session.

  browser search "{query}"
  browser fetch https://one.example,https://two.example
  browser search --help
  browser fetch --help

Search returns ranked URLs. Fetch renders pages and returns text; images are not fetched."#;

const MANAGED_RUN_HELP: &str = r#"Run browser commands in an active managed session.

  browser run {sessionid} "open https://example.com"
  browser run {sessionid} "snapshot -i"
  browser run {sessionid} "click @e1"
  browser run {sessionid} "fill @e2 'hello world'"
  browser run {sessionid} "get text @e3"
  browser run {sessionid} "wait --text 'Complete'"

Useful categories:
  navigate       open, back, forward, reload
  inspect        snapshot, get, is
  interact       click, fill, type, select, check, press, scroll
  wait/evaluate  wait, eval

Connection and session lifecycle are managed by Silicon Browser.
Screenshots, PDFs and local recordings write to your machine. Uploads transfer local file bytes.
Downloads support same-origin HTTP links and blob/data links. Button/script/POST downloads,
cross-origin frames, `wait --download` and `--download-path` are unsupported.
Use `browser session end {sessionid} --note "..."` instead of `close`.
Run `browser setup` to install the pinned runner and unlock its version-matched action help."#;

#[derive(Parser, Debug)]
#[command(
    name = "browser",
    version,
    about = "Managed remote browsers and fast web discovery",
    long_about = format!("Silicon Browser has two daily paths:\n  remote-browser   interaction-heavy work in an authenticated browser\n  search-and-fetch read-heavy research without a browser session\n\nRun `browser --help remote-browser` or `browser --help search-and-fetch` for the shortest useful flow.\n\nSource: https://github.com/unlikefraction/silicon-browser\nDocs: {BROWSER_URL}/docs\nRust crate: https://crates.io/crates/silicon-browser"),
    disable_help_subcommand = true,
    arg_required_else_help = false
)]
struct Cli {
    /// Print structured JSON instead of concise text. Place before the subcommand.
    #[arg(long)]
    json: bool,
    /// Use this Browser backend for one command. `browser config` saves one for every command.
    #[arg(
        long = "browser-backend-url",
        value_name = "URL",
        global = true,
        env = BROWSER_BACKEND_URL_VAR,
        hide_env_values = true
    )]
    backend: Option<String>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Work this program starts for itself, so no command has to wait for it.
    #[command(hide = true)]
    Background {
        #[arg(value_enum)]
        job: BackgroundJob,
        session_id: String,
    },
    /// Print this application's Silicon Accounts identifier.
    Accounts,
    /// Exchange a Silicon Accounts short-lived token and remember the session.
    #[command(
        long_about = "Request an SLT with `silicon-accounts login --app browser`, then run `browser login --slt TOKEN`. Browser never receives a Silicon's STK."
    )]
    Login {
        token: Option<String>,
        #[arg(long, conflicts_with = "token")]
        slt: Option<String>,
        #[command(subcommand)]
        command: Option<LoginCommand>,
    },
    /// Submit a reproducible bug report to the public GitHub repository.
    #[command(name = "report-bug", visible_alias = "bug", visible_alias = "bug-report")]
    ReportBug {
        /// Short issue title.
        #[arg(long)]
        title: String,
        /// Reproduction, observed output, and expected behavior.
        #[arg(long)]
        details: String,
        /// Optional GitHub PR/branch/commit that fixes the issue.
        #[arg(long, visible_alias = "pr-ref")]
        pr: Option<String>,
    },
    /// Install/check the runner and authenticate with a Silicon Accounts short-lived token.
    Setup,
    /// Remove the saved login on this machine.
    Logout,
    /// Show or change the settings saved on this machine.
    #[command(
        long_about = "Show or change the settings saved on this machine.\n\n  browser config\n  browser config set browser-backend-url https://backend.browser.example\n  browser config unset browser-backend-url\n\nA flag or an environment variable wins over a saved setting. Each backend has its own sign-in, so after a change sign in again; the earlier sign-in stays for when you change back."
    )]
    Config {
        #[command(subcommand)]
        command: Option<ConfigCommand>,
    },
    /// Manage persistent browser identities.
    Profile(Service<ProfileCommand>),
    /// List proxy locations available to new profiles.
    Proxy(Service<ProxyCommand>),
    /// Start, inspect, share, and end browser sessions.
    Session(Service<SessionCommand>),
    /// Run one browser command inside a managed session.
    Run(RunArgs),
    /// List and manage visual recordings.
    Recording(Service<RecordingCommand>),
    /// Inspect browser and proxy usage.
    Usage(Service<UsageCommand>),
    /// Find ranked URLs quickly with Silicon Browser.
    Search(SearchArgs),
    /// Render URLs and return extracted text with Silicon Browser.
    Fetch(FetchArgs),
}

#[derive(Subcommand, Debug)]
enum LoginCommand {
    /// Report whether the stored session is authenticated.
    Status,
}

#[derive(Subcommand, Debug)]
enum ConfigCommand {
    /// Save a setting for every later command.
    Set { name: SettingName, value: String },
    /// Remove a saved setting.
    Unset { name: SettingName },
}

#[derive(clap::ValueEnum, Clone, Copy, Debug)]
enum SettingName {
    BrowserBackendUrl,
}

#[derive(Args, Debug)]
struct Service<T: clap::Subcommand> {
    #[command(subcommand)]
    command: Option<T>,
}

#[derive(Subcommand, Debug)]
enum ProfileCommand {
    /// List profiles visible to you.
    #[command(visible_alias = "list")]
    Ls,
    /// Show one profile.
    Show { profile_id: String },
    /// Create a persistent profile; its location can never be changed.
    New {
        #[arg(long)]
        name: String,
        #[arg(long)]
        location: String,
        /// Share with lowercase c:handle or si:handle IDs, comma-separated (optional @).
        /// Unknown IDs stay pending until their account signs in. The owner keeps access.
        #[arg(long, default_value = "[]")]
        access: String,
    },
    /// Change only a profile's name or access list.
    Set {
        profile_id: String,
        #[arg(long)]
        name: Option<String>,
        /// Replace sharing with lowercase c:handle or si:handle IDs (optional @).
        /// Unknown IDs stay pending until their account signs in. The owner keeps access.
        #[arg(long)]
        access: Option<String>,
    },
    /// Retire a profile without deleting its history.
    End {
        profile_id: String,
        #[arg(long)]
        note: String,
    },
}

#[derive(Subcommand, Debug)]
enum ProxyCommand {
    /// List locations a profile can be pinned to.
    #[command(visible_alias = "list")]
    Ls,
}

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
enum BackgroundJob {
    Prepare,
    Relay,
    Renew,
}

#[derive(Subcommand, Debug)]
enum SessionCommand {
    /// Start a profile-backed or incognito session.
    New {
        profile_id: Option<String>,
        #[arg(long, conflicts_with = "profile_id")]
        incognito: bool,
        #[arg(long)]
        name: String,
        #[arg(long)]
        description: String,
        /// Session duration: 15m, 30m, 45m, 60m, 120m, or 240m. Defaults to 15m for incognito; required for profiles.
        #[arg(long)]
        ttl: Option<SessionTtl>,
        /// Language websites are asked for, such as en-US, de-DE or ja. English everywhere by default;
        /// `location` follows the browser's location.
        #[arg(long)]
        language: Option<PageLanguage>,
    },
    /// List visible sessions.
    #[command(visible_alias = "list")]
    Ls {
        #[arg(long)]
        filter: Option<String>,
    },
    /// Show session state and accrued usage.
    Show { session_id: String },
    /// Return a Silicon Browser link for a running session.
    Live { session_id: String },
    /// Stop and store a session.
    End {
        session_id: String,
        #[arg(long)]
        note: String,
    },
}

#[derive(Args, Debug)]
struct RunArgs {
    session_id: String,
    /// One quoted browser command, passed without semantic rewriting.
    command: String,
    /// Additional browser command arguments.
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    flags: Vec<String>,
}

#[derive(Subcommand, Debug)]
enum RecordingCommand {
    /// List recordings by session name and id.
    #[command(visible_alias = "list")]
    Ls {
        /// AND-separated discovery pipeline. Fields: `profile:<id>`, `for:@identity`,
        /// `name:<pattern>`, `description:<pattern>`, `contains:<text>`, and
        /// `is:incognito|mine|shared`. Text patterns accept `^prefix` and `*` wildcards.
        #[arg(long, value_name = "PIPELINE")]
        filter: Option<String>,
    },
    /// Show a recording, with the link to its video when it can be watched.
    ///
    /// A video can be watched for a day after it is stored. Then it moves to an archive.
    Show { session_id: String },
    /// Ask for an archived recording. It takes up to 48 hours, and can be watched for a week.
    Request { session_id: String },
    /// Hide a recording in Browser.
    Rm { session_id: String },
}

#[derive(Subcommand, Debug)]
enum UsageCommand {
    /// Read current browser capacity of the shared provider account.
    Limits,
    /// List per-session usage.
    #[command(visible_alias = "list")]
    Ls {
        #[arg(long)]
        filter: Option<String>,
    },
    /// Show usage for one accessible session.
    Show { session_id: String },
}

#[derive(Args, Debug)]
struct SearchArgs {
    query: String,
    /// Search currently supports only `web`; `news` and `research` are rejected.
    #[arg(long = "type", value_enum, default_value = "web")]
    search_type: SearchTypeArg,
    #[arg(long, value_delimiter = ',')]
    include_domains: Vec<String>,
    #[arg(long, value_delimiter = ',')]
    exclude_domains: Vec<String>,
    #[arg(long)]
    location: Option<String>,
    #[arg(long)]
    language: Option<String>,
    /// Currently unsupported by the search service.
    #[arg(long = "recency")]
    recency_minutes: Option<u64>,
    /// Currently unsupported by the search service.
    #[arg(long, value_parser = cli_date)]
    after: Option<NaiveDate>,
    /// Currently unsupported by the search service.
    #[arg(long, value_parser = cli_date)]
    before: Option<NaiveDate>,
    /// Currently unsupported by the search service.
    #[arg(long)]
    pub_year_min: Option<i32>,
    /// Currently unsupported by the search service.
    #[arg(long)]
    pub_year_max: Option<i32>,
    #[arg(long, default_value_t = 0)]
    page: u8,
}

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
enum SearchTypeArg {
    Web,
    News,
    Research,
}

impl From<SearchTypeArg> for SearchType {
    fn from(value: SearchTypeArg) -> Self {
        match value {
            SearchTypeArg::Web => Self::Web,
            SearchTypeArg::News => Self::News,
            SearchTypeArg::Research => Self::Research,
        }
    }
}

#[derive(Args, Debug)]
struct FetchArgs {
    /// URLs as separate arguments, comma-separated, or `[url,url]`.
    #[arg(required = true)]
    urls: Vec<String>,
    #[arg(long, value_enum, default_value = "markdown")]
    format: FetchFormatArg,
    #[arg(long)]
    links: bool,
    #[arg(long)]
    image_links: bool,
    /// Currently unsupported by the search service.
    #[arg(long = "ttl")]
    ttl_seconds: Option<u64>,
    /// Currently unsupported by the search service.
    #[arg(long = "timeout")]
    timeout_ms: Option<u64>,
    /// Currently unsupported by the search service.
    #[arg(long, value_delimiter = ',')]
    include_selectors: Vec<String>,
    /// Currently unsupported by the search service.
    #[arg(long, value_delimiter = ',')]
    exclude_selectors: Vec<String>,
}

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
enum FetchFormatArg {
    Markdown,
    Html,
    Json,
}

impl From<FetchFormatArg> for FetchFormat {
    fn from(value: FetchFormatArg) -> Self {
        match value {
            FetchFormatArg::Markdown => Self::Markdown,
            FetchFormatArg::Html => Self::Html,
            FetchFormatArg::Json => Self::Json,
        }
    }
}

fn main() -> ExitCode {
    let raw: Vec<String> = std::env::args().collect();
    if let Some(code) = special_help(&raw) {
        return code;
    }
    let cli = Cli::parse_from(parse_arguments(&raw));
    match execute(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("browser: {error}");
            ExitCode::from(error_exit_code(error.as_ref()))
        }
    }
}

fn parse_arguments(raw: &[String]) -> Vec<String> {
    if raw.get(1).is_some_and(|command| command != "run")
        && let Some(index) = raw.iter().position(|argument| argument == "--json")
        && index > 1
    {
        let mut parsed = raw.to_vec();
        let json = parsed.remove(index);
        parsed.insert(1, json);
        parsed
    } else {
        raw.to_vec()
    }
}

#[derive(Debug)]
struct RunnerExit(i32);

impl std::fmt::Display for RunnerExit {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "browser command exited with {}", self.0)
    }
}

impl std::error::Error for RunnerExit {}

fn error_exit_code(error: &(dyn std::error::Error + 'static)) -> u8 {
    error.downcast_ref::<RunnerExit>().and_then(|exit| u8::try_from(exit.0).ok()).filter(|code| *code != 0).unwrap_or(1)
}

fn special_help(raw: &[String]) -> Option<ExitCode> {
    match raw.get(1..).unwrap_or_default() {
        [flag, topic] if flag == "--help" && topic == "remote-browser" => {
            println!("{REMOTE_HELP}");
            Some(ExitCode::SUCCESS)
        }
        [flag, topic] if flag == "--help" && topic == "search-and-fetch" => {
            println!("{DISCOVERY_HELP}");
            Some(ExitCode::SUCCESS)
        }
        [command, flag] if command == "run" && matches!(flag.as_str(), "--help" | "-h") => {
            match silicon_browser::setup::runner_help(runtime::controller_binary(), "{sessionid}") {
                Ok(help) => {
                    println!("{help}");
                }
                Err(error) => {
                    eprintln!("warning: {error}");
                    println!("{MANAGED_RUN_HELP}");
                }
            }
            Some(ExitCode::SUCCESS)
        }
        _ => None,
    }
}

fn execute(cli: Cli) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(command) = &cli.command
        && print_service_verbs(command, cli.json)?
    {
        return Ok(());
    }
    // These need no backend, so a damaged setting never stops them.
    match &cli.command {
        Some(Command::Accounts) => {
            let info = AccountsInfo { app_id: "browser".into() };
            if cli.json {
                print_json(&info)?;
            } else {
                println!("{}", info.app_id);
            }
            return Ok(());
        }
        Some(Command::ReportBug { title, details, pr }) => {
            return report_bug(title, details, pr.as_deref(), cli.json);
        }
        Some(Command::Config { command: Some(change) }) => return change_setting(change, cli.json),
        _ => {}
    }
    let (root_backend, chosen_by) = backend_url(cli.backend.as_deref(), &default_home())?;
    let backend = root_backend.as_str();
    match &cli.command {
        Some(Command::Config { .. }) => {
            if cli.json {
                print_json(&serde_json::json!({"browser-backend-url": {"value": backend, "from": chosen_by}}))?;
            } else {
                println!("browser-backend-url  {backend}  ({chosen_by})");
            }
            return Ok(());
        }
        Some(Command::Login { command: Some(LoginCommand::Status), .. }) => {
            return login_status(backend, cli.json);
        }
        Some(Command::Login { token, slt, command: None }) if token.is_some() || slt.is_some() => {
            let token = slt.as_ref().or(token.as_ref()).expect("token checked above");
            let (home, mut state) = load_selected_state(backend)?;
            let request = AuthExchangeRequest { short_lived_token: token.clone() };
            let auth = Client::exchange(backend, &request)?;
            apply_auth_session(&mut state, &home, auth)?;
            if cli.json {
                print_json(&serde_json::json!({"authenticated": true, "identity": state.identity_id}))?;
            } else {
                println!("authenticated as {}", state.identity_id.as_deref().unwrap_or("authenticated"));
            }
            return Ok(());
        }
        Some(Command::Logout) => {
            let (home, _) = load_selected_state(backend)?;
            State::update(&home, |state| {
                state.clear_login();
            })?;
            if cli.json {
                print_json(&serde_json::json!({"authenticated": false}))?;
            } else {
                println!("signed out");
            }
            return Ok(());
        }
        Some(Command::Login { token: None, slt: None, command: None }) => {
            return Err("usage: browser login --slt <short-lived-token>".into());
        }
        _ => {}
    }
    let (home, mut state) = load_selected_state(backend)?;
    if state.stored_token().is_some() && state.credential_generation.is_none() {
        state = State::update(&home, |saved| {
            if saved.credential_generation.is_none() {
                saved.credential_generation = Some(uuid::Uuid::new_v4().to_string());
            }
        })?;
    }

    if let Some(Command::Setup) = &cli.command {
        // Refresh stored credentials against their stored issuer before applying
        // one-command overrides. Setup is also the recovery path, so a failed refresh must not
        // prevent an interactive replacement with a new single-use Silicon Accounts token. Any explicit
        // environment credential takes precedence, including an slt_ token that setup will
        // exchange, so it must not first rotate an unrelated stored credential.
        let refresh_failure = if environment_auth_token().is_some() {
            None
        } else {
            refresh_if_needed(&mut state, &home).err().map(|error| error.to_string())
        };
        setup(&mut state, &home, cli.json, refresh_failure.as_deref())?;
        return Ok(());
    }

    if let Some(command) = &cli.command
        && print_service_verbs(command, cli.json)?
    {
        return Ok(());
    }

    validate_runtime_environment_auth(&state)?;
    refresh_if_needed(&mut state, &home)?;
    let Some(command) = cli.command else {
        let client = client(&state)?;
        let identity = client.me()?;
        let services = client.services()?;
        if cli.json {
            print_json(&serde_json::json!({
                "identity": identity,
                "services": services
            }))?;
        } else {
            println!("{} ({:?})", identity.name, identity.kind);
            if services.is_empty() {
                println!("services: not advertised for this credential");
            } else {
                println!("services: {}", services.join(", "));
            }
        }
        return Ok(());
    };

    let client = client(&state)?;
    dispatch(&client, command, cli.json, &state, &home)
}

/// Browser's backend and what chose it: the flag or the environment, then the saved setting, then the default.
fn backend_url(
    given: Option<&str>,
    root: &std::path::Path,
) -> Result<(String, &'static str), Box<dyn std::error::Error>> {
    refuse_renamed(&["SB_BACKEND_URL"], |name| std::env::var(name).ok())?;
    let (url, chosen_by) = match given {
        Some(url) => (url.to_owned(), "flag or environment"),
        None => match Settings::load(root)?.browser_backend_url {
            Some(url) => (url, "saved setting"),
            None => (BROWSER_BACKEND_URL.to_owned(), "default"),
        },
    };
    Ok((silicon_browser::normalize_backend_url(&url)?, chosen_by))
}

fn change_setting(change: &ConfigCommand, json: bool) -> Result<(), Box<dyn std::error::Error>> {
    let value = match change {
        ConfigCommand::Set { name: SettingName::BrowserBackendUrl, value } => {
            Some(silicon_browser::normalize_backend_url(value)?)
        }
        ConfigCommand::Unset { name: SettingName::BrowserBackendUrl } => None,
    };
    Settings { browser_backend_url: value.clone() }.save(&default_home())?;
    if json {
        print_json(&serde_json::json!({"browser-backend-url": value}))?;
    } else if let Some(url) = value {
        println!("Saved browser-backend-url {url}. Sign in there with `browser login` if you have not yet.");
    } else {
        println!("Removed the saved browser-backend-url.");
    }
    Ok(())
}

fn report_bug(title: &str, details: &str, pr: Option<&str>, json: bool) -> Result<(), Box<dyn std::error::Error>> {
    if title.trim().is_empty() || details.trim().is_empty() {
        return Err("--title and --details must both be non-empty".into());
    }
    let mut body = format!(
        "## Reproduction and observed behavior\n\n{details}\n\n---\n\nCLI version: {}\nRepository: https://github.com/unlikefraction/silicon-browser\nDocumentation: {BROWSER_URL}/docs\nRust package: https://crates.io/crates/silicon-browser",
        env!("CARGO_PKG_VERSION")
    );
    if let Some(pr) = pr.filter(|value| !value.trim().is_empty()) {
        body.push_str(&format!("\n\nProposed fix: {pr}"));
    }
    let mut child = std::process::Command::new("gh")
        .args(["issue", "create", "--repo", "unlikefraction/silicon-browser", "--title", title, "--body-file", "-"])
        .env("GH_PROMPT_DISABLED", "1")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|error| {
            format!("cannot submit bug report: `gh` is required (install GitHub CLI and authenticate first): {error}")
        })?;
    child
        .stdin
        .take()
        .ok_or("cannot submit bug report: GitHub CLI stdin was unavailable")?
        .write_all(body.as_bytes())?;
    let output = child.wait_with_output()?;
    if !output.status.success() {
        let message = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return Err(format!(
            "GitHub rejected bug report (exit {}): {}",
            output.status,
            if message.is_empty() { "no diagnostic output" } else { &message }
        )
        .into());
    }
    let url = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if json {
        print_json(&serde_json::json!({"submitted": true, "url": url}))?;
    } else {
        println!("bug report submitted: {url}");
    }
    Ok(())
}

fn load_selected_state(backend: &str) -> Result<(std::path::PathBuf, State), Box<dyn std::error::Error>> {
    let home = state::home_for_backend(&default_home(), backend)?;
    let state = State::load(&home)?;
    Ok((home, state))
}

fn login_status(backend: &str, json: bool) -> Result<(), Box<dyn std::error::Error>> {
    let (home, mut state) = load_selected_state(backend)?;
    validate_runtime_environment_auth(&state)?;
    let refresh = refresh_if_needed(&mut state, &home);
    if let Err(error) = refresh {
        if !is_unauthenticated(error.as_ref()) {
            return Err(error);
        }
        if json {
            print_json(&serde_json::json!({"authenticated": false}))?;
        } else {
            println!("not authenticated");
        }
        return Ok(());
    }
    let identity = match state.token() {
        Some(token) => match client_with_token(&state, &token).and_then(|client| Ok(client.me()?)) {
            Ok(identity) => Some(identity),
            Err(error) if is_unauthenticated(error.as_ref()) => None,
            Err(error) => return Err(error),
        },
        None => None,
    };
    if json {
        print_json(&serde_json::json!({"authenticated": identity.is_some(), "identity": identity}))?;
    } else if let Some(identity) = identity {
        println!("authenticated as {} ({:?}, {})", identity.name, identity.kind, identity.id);
    } else {
        println!("not authenticated");
    }
    Ok(())
}

fn is_unauthenticated(error: &(dyn std::error::Error + 'static)) -> bool {
    matches!(error.downcast_ref::<silicon_browser::Error>(), Some(silicon_browser::Error::Api { code, .. }) if code == "unauthenticated")
}

fn environment_auth_token() -> Option<String> {
    std::env::var("SB_AUTHTOKEN").ok().filter(|token| !token.trim().is_empty())
}

fn validate_runtime_environment_auth(state: &State) -> Result<(), Box<dyn std::error::Error>> {
    let Some(token) = environment_auth_token() else {
        return Ok(());
    };
    if accounts_access_token(&token) {
        return Ok(());
    }
    if token.starts_with("slt_") && state.stored_token().is_some() {
        // An exported single-use setup token must never shadow the access token obtained
        // from it. State::token deliberately ignores this known family.
        return Ok(());
    }
    if token.starts_with("slt_") {
        return Err(
            "SB_AUTHTOKEN contains a Silicon Accounts slt_ short-lived token; run `browser setup` to exchange it"
                .into(),
        );
    }
    Err("SB_AUTHTOKEN must be a Silicon Accounts JWT access token, or an slt_ short-lived token exchanged with `browser setup`"
        .into())
}

fn print_service_verbs(command: &Command, json: bool) -> Result<bool, serde_json::Error> {
    let verbs: Option<&[&str]> = match command {
        Command::Profile(Service { command: None }) => Some(&["ls", "show", "new", "set", "end"]),
        Command::Proxy(Service { command: None }) => Some(&["ls"]),
        Command::Session(Service { command: None }) => Some(&["new", "ls", "show", "live", "end"]),
        Command::Recording(Service { command: None }) => Some(&["ls", "show", "request", "rm"]),
        Command::Usage(Service { command: None }) => Some(&["ls", "show"]),
        _ => None,
    };
    let Some(verbs) = verbs else {
        return Ok(false);
    };
    if json {
        print_json(&serde_json::json!({ "verbs": verbs }))?;
    } else {
        println!("verbs: {}", verbs.join(", "));
    }
    Ok(true)
}

fn setup(
    state: &mut State,
    home: &std::path::Path,
    json: bool,
    refresh_failure: Option<&str>,
) -> Result<(), Box<dyn std::error::Error>> {
    let explicit_env = environment_auth_token();
    let environment_kind = explicit_env.as_deref().map(setup_environment_token_kind).transpose()?;
    let can_replace_auth = explicit_env.is_none() && io::stdin().is_terminal();
    let mut exchanged = false;
    if environment_kind == Some(SetupEnvironmentTokenKind::ShortLived) {
        exchange_setup_token_value(state, home, explicit_env.expect("classified token exists"))?;
        exchanged = true;
    }
    if !exchanged
        && setup_needs_initial_exchange(
            environment_kind == Some(SetupEnvironmentTokenKind::Access),
            state.stored_token().is_some(),
            refresh_failure.is_some(),
        )
    {
        if !io::stdin().is_terminal() {
            if let Some(error) = refresh_failure {
                return Err(format!(
                    "stored authentication could not be refreshed: {error}; rerun `browser setup` interactively with a new Silicon Accounts short-lived token"
                )
                .into());
            }
            return Err(
                "no auth token: set SB_AUTHTOKEN to a JWT access token, or run `browser setup` with a Silicon Accounts slt_ short-lived token"
                    .into(),
            );
        }
        exchange_setup_token(state, home)?;
        exchanged = true;
    }

    // Verify the exact access token before installing anything or printing success.
    let mut setup_client = client_for_setup(state, exchanged)?;
    let identity = match validate_setup_client(&setup_client) {
        Ok(identity) => identity,
        Err(_) if can_replace_auth && !exchanged => {
            exchange_setup_token(state, home)?;
            setup_client = client_for_setup(state, true)?;
            validate_setup_client(&setup_client)?
        }
        Err(error) => return Err(error.into()),
    };
    let expected_generation = state.credential_generation.clone();
    let expected_token = state.stored_token().map(str::to_owned);
    let expected_backend = state.backend_url.clone();
    let services = setup_client.services()?;
    state.identity_id = Some(identity.id.clone());
    state.services.clone_from(&services);
    let persisted_services = services.clone();
    // An environment access token belongs only to this invocation. Its validated identity
    // must never be attached to a different stored access/refresh credential.
    if environment_kind != Some(SetupEnvironmentTokenKind::Access) {
        let mut applied = false;
        State::update(home, |latest| {
            if latest.credential_generation == expected_generation
                && latest.stored_token() == expected_token.as_deref()
                && latest.backend_url == expected_backend
            {
                latest.identity_id = Some(identity.id);
                latest.services = persisted_services;
                applied = true;
            }
        })?;
        if !applied {
            return Err("sign-in changed during setup; run setup again".into());
        }
    }

    let mut setup_events = Vec::new();
    let controller_directory = default_home().join("bin");
    state::secure_home(&controller_directory, true)?;
    let controller_lock = state::open_lock_file(&controller_directory.join("setup.lock"))?;
    fs2::FileExt::lock_exclusive(&controller_lock)?;
    let mut report_setup_event = |event| {
        if !json {
            eprintln!("{}", setup_event(&event));
        }
        setup_events.push(format!("{event:?}"));
    };
    let status = if let Some(binary) = std::env::var_os("SB_CONTROLLER_BIN") {
        report_setup_event(silicon_browser::setup::SetupEvent::Checking);
        let status = silicon_browser::setup::runner_status(binary);
        if !status.ready {
            return Err(format!(
                "SB_CONTROLLER_BIN must point to browser controller {}",
                silicon_browser::setup::AGENT_BROWSER_VERSION
            )
            .into());
        }
        report_setup_event(silicon_browser::setup::SetupEvent::Ready(status.clone()));
        status
    } else {
        silicon_browser::setup::ensure_runner(&controller_directory, report_setup_event)?
    };
    if json {
        print_json(&serde_json::json!({
            "ready": status.ready,
            "runner_version": status.version,
            "identity": state.identity_id,
            "services": services,
            "events": setup_events
        }))?;
    } else {
        println!("ready: {}", state.identity_id.as_deref().unwrap_or("authenticated"));
    }
    Ok(())
}

fn setup_needs_initial_exchange(has_environment_token: bool, has_stored_token: bool, refresh_failed: bool) -> bool {
    !has_environment_token && (!has_stored_token || refresh_failed)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SetupEnvironmentTokenKind {
    ShortLived,
    Access,
}

fn setup_environment_token_kind(token: &str) -> Result<SetupEnvironmentTokenKind, Box<dyn std::error::Error>> {
    if token.starts_with("slt_") {
        Ok(SetupEnvironmentTokenKind::ShortLived)
    } else if accounts_access_token(token) {
        Ok(SetupEnvironmentTokenKind::Access)
    } else {
        Err("SB_AUTHTOKEN must use Silicon Accounts slt_ short-lived-token or JWT access-token form".into())
    }
}

fn client_for_setup(state: &State, prefer_stored_token: bool) -> Result<Client, Box<dyn std::error::Error>> {
    if !prefer_stored_token {
        return client(state);
    }
    let token = state.stored_token().ok_or("Silicon Accounts exchange did not produce a stored access token")?;
    client_with_token(state, token)
}

fn exchange_setup_token(state: &mut State, home: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    let short_lived_token = rpassword::prompt_password(
        "Silicon Accounts slt_ short-lived token (never your password or long-lived credential): ",
    )?;
    exchange_setup_token_value(state, home, short_lived_token)
}

fn exchange_setup_token_value(
    state: &mut State,
    home: &std::path::Path,
    short_lived_token: String,
) -> Result<(), Box<dyn std::error::Error>> {
    let auth = Client::exchange_with_transport(
        state.backend_url.clone(),
        &AuthExchangeRequest { short_lived_token },
        std::sync::Arc::new(transport(state)?),
    )?;
    apply_auth_session(state, home, auth)
}

fn validate_setup_client(client: &Client) -> Result<Identity, silicon_browser::Error> {
    client.me()
}

fn apply_auth_session(
    state: &mut State,
    home: &std::path::Path,
    auth: AuthSession,
) -> Result<(), Box<dyn std::error::Error>> {
    let backend_url = state.backend_url.clone();
    let credential_generation = uuid::Uuid::new_v4().to_string();
    state.credential_generation = Some(credential_generation.clone());
    let access_token = auth.access_token;
    let refresh_token = auth.refresh_token;
    let expires_at = auth.expires_at.to_rfc3339();
    let identity_id = auth.identity.id;
    let services = auth.services;

    state.set_tokens(access_token.clone(), Some(refresh_token.clone()), Some(expires_at.clone()));
    state.identity_id = Some(identity_id.clone());
    state.services.clone_from(&services);
    State::update(home, move |latest| {
        latest.set_tokens(access_token, Some(refresh_token), Some(expires_at));
        latest.identity_id = Some(identity_id);
        latest.credential_generation = Some(credential_generation);
        latest.services = services;
        // Stored credentials and their issuer are one indivisible binding.
        // Runtime overrides normally stay ephemeral, but setup has replaced the identity.
        latest.backend_url = backend_url;
    })?;
    Ok(())
}

fn dispatch(
    client: &Client,
    command: Command,
    json: bool,
    state: &State,
    home: &std::path::Path,
) -> Result<(), Box<dyn std::error::Error>> {
    match command {
        Command::Accounts | Command::Login { .. } | Command::ReportBug { .. } => unreachable!(),
        Command::Setup | Command::Logout | Command::Config { .. } => unreachable!(),
        Command::Profile(service) => profile(client, service.command, json)?,
        Command::Proxy(service) => match service.command {
            None => println!("verbs: ls"),
            Some(ProxyCommand::Ls) => output(&client.proxy_locations()?, json, |locations| {
                for location in locations {
                    println!("{}\t{}", location.code, location.name);
                }
            })?,
        },
        Command::Session(service) => session(client, service.command, json, state, home)?,
        Command::Run(args) => {
            let stdout = io::stdout();
            let stderr = io::stderr();
            let mut stdout = stdout.lock();
            let mut stderr = stderr.lock();
            let mut output_error = None;
            let runtime = runtime::Runtime::new(home, state)?;
            let result = runtime.run(client, &args.session_id, &args.command, &args.flags, |event| {
                if output_error.is_none()
                    && let Err(error) = write_run_event(&mut stdout, &mut stderr, event, json)
                {
                    output_error = Some(error);
                }
            });
            if let Some(error) = output_error {
                return Err(error.into());
            }
            let result = result?.result;
            if !result.succeeded() {
                return Err(Box::new(RunnerExit(result.exit_code)));
            }
        }
        Command::Background { job, session_id } => {
            let runtime = runtime::Runtime::new(home, state)?;
            match job {
                BackgroundJob::Prepare => runtime.prepare(client, &session_id)?,
                BackgroundJob::Renew => runtime.renew(client, &session_id)?,
                BackgroundJob::Relay => runtime.relay(&session_id)?,
            }
        }
        Command::Recording(service) => recording(client, service.command, json)?,
        Command::Usage(service) => usage(client, service.command, json)?,
        Command::Search(args) => {
            let request = SearchRequest {
                query: args.query,
                search_type: args.search_type.into(),
                include_domains: normalize_list(args.include_domains),
                exclude_domains: normalize_list(args.exclude_domains),
                location: args.location,
                language: args.language,
                recency_minutes: args.recency_minutes,
                after: args.after,
                before: args.before,
                pub_year_min: args.pub_year_min,
                pub_year_max: args.pub_year_max,
                page: args.page,
            };
            output(&client.search(&request)?, json, |response| {
                for result in &response.results {
                    println!("{}\t{}\t{}", result.rank, result.title, result.url);
                }
            })?;
        }
        Command::Fetch(args) => {
            let request = FetchRequest {
                urls: parse_urls(args.urls)?,
                format: args.format.into(),
                links: args.links,
                image_links: args.image_links,
                ttl_seconds: args.ttl_seconds,
                timeout_ms: args.timeout_ms,
                include_selectors: normalize_list(args.include_selectors),
                exclude_selectors: normalize_list(args.exclude_selectors),
            };
            output(&client.fetch(&request)?, json, |response| {
                for item in &response.items {
                    if let Some(content) = &item.content {
                        if response.items.len() > 1 {
                            println!("--- {} ---", item.url);
                        }
                        println!("{content}");
                    } else if let Some(error) = &item.error {
                        eprintln!("{}: {}", item.url, error.message);
                    }
                }
            })?;
        }
    }
    Ok(())
}

fn write_run_event(stdout: &mut impl Write, stderr: &mut impl Write, event: &RunEvent, json: bool) -> io::Result<()> {
    if json {
        serde_json::to_writer(&mut *stdout, event).map_err(io::Error::other)?;
        writeln!(stdout)?;
    } else {
        match event {
            RunEvent::Stdout { chunk } => write!(stdout, "{chunk}")?,
            RunEvent::Stderr { chunk } => write!(stderr, "{chunk}")?,
            RunEvent::Warning { message } => writeln!(stderr, "warning: {message}")?,
            _ => {}
        }
    }
    stdout.flush()?;
    stderr.flush()
}

/// Create something exactly once, even when an answer is lost on the way back.
fn create_once<T>(create: impl Fn(&str) -> Result<T, Error>) -> Result<T, Error> {
    let key = uuid::Uuid::new_v4().to_string();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(90);
    let mut lost = 0;
    loop {
        match create(&key) {
            Err(Error::Transport(_)) if lost < 2 => lost += 1,
            // Our own first request is still running.
            Err(error) if lost > 0 && error.code() == Some("request_in_progress") => {}
            result => return result,
        }
        if std::time::Instant::now() > deadline {
            return create(&key);
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
}

fn profile(client: &Client, command: Option<ProfileCommand>, json: bool) -> Result<(), Box<dyn std::error::Error>> {
    match command {
        None => println!("verbs: ls, show, new, set, end"),
        Some(ProfileCommand::Ls) => output(&client.profiles(None)?, json, |profiles| {
            for profile in profiles {
                println!("{}\t{}\t{}", profile.name, profile.id, profile.location.code);
            }
        })?,
        Some(ProfileCommand::Show { profile_id }) => output(&client.profile(&profile_id)?, json, print_profile)?,
        Some(ProfileCommand::New { name, location, access }) => {
            let request = ProfileCreate { name, location, access: parse_access(&access)? };
            let made = create_once(|key| client.create_profile_once(&request, key))?;
            output(&made, json, |profile| println!("{}", profile.id))?;
        }
        Some(ProfileCommand::Set { profile_id, name, access }) => {
            let request = ProfileUpdate { name, access: access.as_deref().map(parse_access).transpose()? };
            output(&client.update_profile(&profile_id, &request)?, json, print_profile)?;
        }
        Some(ProfileCommand::End { profile_id, note }) => {
            output(&client.end_profile(&profile_id, &ProfileEnd { note })?, json, print_profile)?;
        }
    }
    Ok(())
}

fn session(
    client: &Client,
    command: Option<SessionCommand>,
    json: bool,
    state: &State,
    home: &std::path::Path,
) -> Result<(), Box<dyn std::error::Error>> {
    match command {
        None => println!("verbs: new, ls, show, live, end"),
        Some(SessionCommand::New { profile_id, incognito, name, description, ttl, language }) => {
            let ttl = match (incognito, ttl) {
                (true, None) => SessionTtl::Minutes15,
                (false, None) => return Err("--ttl is required for a profile session".into()),
                (_, Some(ttl)) => ttl,
            };
            let request = SessionCreate { profile_id, incognito, name, description, ttl, language };
            let made = create_once(|key| client.create_session_once(&request, key))?;
            output(&made, json, |session| println!("{}", session.id))?;
            runtime::in_background("prepare", &made.id, client.base_url());
        }
        Some(SessionCommand::Ls { filter }) => output(&client.sessions(filter.as_deref())?, json, |sessions| {
            for session in sessions {
                println!("{}", session.id);
            }
        })?,
        Some(SessionCommand::Show { session_id }) => output(&client.session(&session_id)?, json, print_session)?,
        Some(SessionCommand::Live { session_id }) => {
            output(&client.live(&session_id)?, json, |live| println!("{}", live.url))?
        }
        Some(SessionCommand::End { session_id, note }) => {
            let runtime = runtime::Runtime::new(home, state)?;
            let ended = client.end_session(&session_id, &SessionEnd { note })?;
            runtime.forget_connection(&session_id)?;
            output(&ended, json, print_session)?;
        }
    }
    Ok(())
}

fn recording(client: &Client, command: Option<RecordingCommand>, json: bool) -> Result<(), Box<dyn std::error::Error>> {
    match command {
        None => println!("verbs: ls, show, request, rm"),
        Some(RecordingCommand::Ls { filter }) => output(&client.recordings(filter.as_deref())?, json, |recordings| {
            for recording in recordings {
                println!("{}\t{}", recording.session_name, recording.session_id);
            }
        })?,
        Some(RecordingCommand::Show { session_id }) => output(&client.recording(&session_id)?, json, print_recording)?,
        Some(RecordingCommand::Request { session_id }) => {
            output(&client.request_recording(&session_id)?, json, print_recording)?
        }
        Some(RecordingCommand::Rm { session_id }) => {
            output(&client.trash_recording(&session_id)?, json, print_recording)?
        }
    }
    Ok(())
}

fn usage(client: &Client, command: Option<UsageCommand>, json: bool) -> Result<(), Box<dyn std::error::Error>> {
    match command {
        None => println!("verbs: ls, show, limits"),
        Some(UsageCommand::Limits) => output(&client.usage_limits()?, json, |limits| {
            println!("concurrent browser limit: {}", limits.concurrent_browser_limit);
            println!("scope: shared service account");
            println!("checked: {}", limits.checked_at.to_rfc3339());
        })?,
        Some(UsageCommand::Ls { filter }) => output(&client.usage_list(filter.as_deref())?, json, |items| {
            for item in items {
                println!(
                    "{}\t{:.2}m\t{} {}",
                    item.session_id,
                    item.browser_seconds as f64 / 60.0,
                    money_total(&item.cost),
                    item.cost.total.currency
                );
            }
        })?,
        Some(UsageCommand::Show { session_id: id }) => output(&client.usage(&id)?, json, print_usage)?,
    }
    Ok(())
}

fn client(state: &State) -> Result<Client, Box<dyn std::error::Error>> {
    let token = state.token().ok_or("not signed in: set SB_AUTHTOKEN or run `browser setup`")?;
    client_with_token(state, &token)
}

fn transport(_state: &State) -> Result<silicon_browser::HttpTransport, silicon_browser::Error> {
    Ok(silicon_browser::HttpTransport::default())
}

fn client_with_token(state: &State, token: &str) -> Result<Client, Box<dyn std::error::Error>> {
    let mut transport = transport(state)?;
    if !State::has_environment_access_token() && state.stored_token() == Some(token) {
        let home = state::home_for_backend(&default_home(), &state.backend_url)?;
        let backend = state.backend_url.clone();
        let identity = state.identity_id.clone();
        let generation = state.credential_generation.clone();
        transport = transport.with_unauthorized_recovery(move |request| {
            recover_rejected_access(&home, &backend, identity.as_deref(), generation.as_deref(), request).map_err(
                |error| match error.downcast::<silicon_browser::Error>() {
                    Ok(error) => *error,
                    Err(error) => silicon_browser::Error::Local(format!(
                        "access was rejected and automatic refresh could not complete: {error}"
                    )),
                },
            )
        });
    }
    Ok(Client::with_transport(state.backend_url.clone(), Auth::new(token)?, std::sync::Arc::new(transport))?)
}

fn recover_rejected_access(
    home: &std::path::Path,
    backend: &str,
    identity: Option<&str>,
    generation: Option<&str>,
    request: &silicon_browser::Request,
) -> Result<Option<String>, Box<dyn std::error::Error>> {
    let _guard = refresh_lock(home)?;
    let current = State::load(home)?;
    let matches_binding = |state: &State| {
        identity.is_some()
            && state.identity_id.as_deref() == identity
            && state.backend_url == backend
            && state.credential_generation.as_deref() == generation
    };
    if !matches_binding(&current) {
        return Err("stored identity or backend changed; run the command again with the intended identity".into());
    }
    if current.stored_token() != request.bearer.as_deref() {
        if generation.is_some() && !needs_refresh(&current) {
            return Ok(current.stored_token().map(str::to_owned));
        }
        // A public identity string cannot distinguish another refresh from a concurrent
        // setup with a different Accounts principal. Never transfer queued intent to that token.
        return Err("credentials changed after the rejected request; run the command again".into());
    }
    let refresh = current
        .refresh_token()
        .ok_or("no owned refresh token; run `browser setup` with a fresh Browser token")?
        .to_owned();
    let mut claimed = false;
    State::update(home, |latest| {
        if matches_binding(latest) && latest.refresh_token() == Some(refresh.as_str()) {
            latest.consume_refresh_token();
            claimed = true;
        }
    })?;
    if !claimed {
        return Err("sign-in changed before refreshing; run the command again".into());
    }
    let session = Client::refresh_with_transport(
        backend,
        &AuthRefreshRequest { refresh_token: refresh.clone() },
        std::sync::Arc::new(transport(&current)?),
    )?;
    if Some(session.identity.id.as_str()) != identity {
        return Err("refresh returned a different identity; sign in again".into());
    }
    let mut applied = false;
    let latest = State::update(home, |latest| {
        if matches_binding(latest) && latest.refresh_token().is_none() {
            latest.set_tokens(session.access_token, Some(session.refresh_token), Some(session.expires_at.to_rfc3339()));
            latest.services = session.services;
            applied = true;
        }
    })?;
    if !applied {
        return Err("credentials changed during refresh; run the command again".into());
    }
    Ok(latest.stored_token().map(str::to_owned))
}

fn refresh_if_needed(state: &mut State, home: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    if State::has_environment_access_token() || !needs_refresh(state) {
        return Ok(());
    }
    let _guard = refresh_lock(home)?;
    let current = State::load(home)?;
    if current.credential_generation != state.credential_generation
        || current.identity_id != state.identity_id
        || current.backend_url != state.backend_url
    {
        return Err("sign-in changed while waiting to refresh; run the command again".into());
    }
    if !needs_refresh(&current) {
        *state = current;
        return Ok(());
    }
    let refresh_token = current
        .refresh_token()
        .ok_or("the saved login expired or needs identifier migration and has no refresh token; run `browser setup` with a new Silicon Accounts short-lived token")?
        .to_owned();
    let mut claimed = false;
    State::update(home, |latest| {
        if latest.refresh_token() == Some(refresh_token.as_str())
            && latest.credential_generation == current.credential_generation
            && latest.identity_id == current.identity_id
            && latest.backend_url == current.backend_url
        {
            latest.consume_refresh_token();
            claimed = true;
        }
    })?;
    if !claimed {
        return Err("sign-in changed before refreshing; run the command again".into());
    }
    // Accounts rotates a refresh token once; an uncertain response requires a fresh sign-in.
    let session = Client::refresh_with_transport(
        current.backend_url.clone(),
        &AuthRefreshRequest { refresh_token: refresh_token.clone() },
        std::sync::Arc::new(transport(&current)?),
    )?;
    if current.identity_id.as_deref().is_some_and(|id| account_id(id, "identity").is_ok() && id != session.identity.id)
    {
        return Err("refresh returned a different identity; sign in again".into());
    }
    let mut applied = false;
    let latest = State::update(home, |latest| {
        // A concurrent setup may have replaced the credential while this HTTP request was in
        // flight. Never overwrite that newer credential with this response.
        if latest.refresh_token().is_none()
            && latest.credential_generation == current.credential_generation
            && latest.identity_id == current.identity_id
            && latest.backend_url == current.backend_url
        {
            latest.set_tokens(session.access_token, Some(session.refresh_token), Some(session.expires_at.to_rfc3339()));
            latest.identity_id = Some(session.identity.id);
            latest.services = session.services;
            applied = true;
        }
    })?;
    if !applied {
        return Err("sign-in changed while refreshing; run the command again".into());
    }
    *state = latest;
    Ok(())
}

fn needs_refresh(state: &State) -> bool {
    if state.stored_token().is_none() && state.refresh_token().is_none() {
        return false;
    }
    state.stored_token().is_none()
        || state.identity_id.as_deref().is_none_or(|id| account_id(id, "identity").is_err())
        || state
            .token_expires_at
            .as_deref()
            .and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
            .is_none_or(|expires| expires <= chrono::Utc::now() + chrono::Duration::seconds(60))
}

fn output<T: serde::Serialize>(value: &T, json: bool, text: impl FnOnce(&T)) -> Result<(), serde_json::Error> {
    if json {
        print_json(value)
    } else {
        text(value);
        Ok(())
    }
}

fn print_json<T: serde::Serialize>(value: &T) -> Result<(), serde_json::Error> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

fn print_profile(profile: &Profile) {
    println!("name: {}", profile.name);
    println!("id: {}", profile.id);
    println!("fingerprint: {}", profile.fingerprint);
    println!("location: {}", profile.location.code);
    println!(
        "access: {}",
        profile.access.iter().map(|selector| profile_access_label(profile, selector)).collect::<Vec<_>>().join(", ")
    );
    println!("owner: {}", profile_access_label(profile, &format!("@{}", profile.owner_id)));
    println!("sessions: {}", profile.sessions_run);
    println!("status: {:?}", profile.status);
    println!("created: {}", profile.created_at.to_rfc3339());
}

fn profile_access_label(profile: &Profile, selector: &str) -> String {
    let Some(grant) = profile.access_grants.iter().find(|grant| grant.selector == selector) else {
        return selector.to_owned();
    };
    let label = grant.id.as_ref().map_or_else(|| selector.to_owned(), |id| format!("@{id}"));
    if grant.pending { format!("{label} (Pending)") } else { label }
}

fn print_session(session: &Session) {
    println!("id: {}", session.id);
    println!("profile: {}", session.profile_id.as_deref().unwrap_or("incognito"));
    println!("location: {}", session.location.as_ref().map_or("none", |location| location.code.as_str()));
    if let Some(language) = &session.language {
        println!("language: {language}");
    }
    println!("name: {}", session.name);
    println!("description: {}", session.description);
    println!("status: {:?}", session.status);
    println!("started: {}", session.started_at.to_rfc3339());
    println!("ttl left: {}s", session.ttl_left_seconds_at(chrono::Utc::now()));
    println!("cost: {} {}", money_total(&session.usage.cost), session.usage.cost.total.currency);
}

fn print_recording(recording: &Recording) {
    println!("session: {}", recording.session_id);
    println!("profile: {}", recording.profile_id.as_deref().unwrap_or("incognito"));
    println!("name: {}", recording.session_name);
    println!("description: {}", recording.session_description);
    println!("owner: {}", recording.owner_id);
    println!("actors: {}", recording.participant_ids.join(", "));
    println!("status: {:?}", recording.status);
    println!(
        "briefcase: {}",
        recording.briefcase_link.as_deref().unwrap_or(match (recording.status, recording.storage) {
            (RecordingStatus::Pending, _) => "recording pending",
            (RecordingStatus::Available, Some(RecordingStorage::Archived)) => "in the archive",
            (RecordingStatus::Available, Some(RecordingStorage::Requested)) => "requested, ready within 48 hours",
            (RecordingStatus::Available, _) => "link unavailable",
            (RecordingStatus::Trashed, _) => "trashed",
            (RecordingStatus::Failed, _) => "delivery failed",
        })
    );
    if recording.storage == Some(RecordingStorage::Archived) {
        println!("to watch it: browser recording request {}", recording.session_id);
    }
    if let Some(until) = recording.ready_until {
        println!("can be watched until: {until}");
    }
    if recording.storage.is_some()
        && let Some(purge_at) = recording.purge_at
    {
        println!("deleted on: {purge_at}");
    }
    if let Some(error) = &recording.delivery_error {
        println!("delivery error: {error}");
    }
    println!("duration: {}s", recording.duration_seconds);
    println!("size: {} bytes", recording.size_bytes);
}

fn print_usage(usage: &Usage) {
    println!("browser minutes: {:.2}", usage.browser_seconds as f64 / 60.0);
    println!("proxy GB in: {:.6}", usage.proxy_bytes_in as f64 / 1_000_000_000.0);
    println!("proxy GB out: {:.6}", usage.proxy_bytes_out as f64 / 1_000_000_000.0);
    if usage.proxy_bytes_unclassified > 0 {
        println!(
            "proxy GB unclassified: {:.6} (provider does not report direction)",
            usage.proxy_bytes_unclassified as f64 / 1_000_000_000.0
        );
    }
    println!("browser cost: {} {}", money(&usage.cost.browser), usage.cost.browser.currency);
    println!("proxy in cost: {} {}", money(&usage.cost.proxy_in), usage.cost.proxy_in.currency);
    println!("proxy out cost: {} {}", money(&usage.cost.proxy_out), usage.cost.proxy_out.currency);
    if usage.cost.proxy_unclassified.micros > 0 {
        println!(
            "proxy unclassified cost: {} {}",
            money(&usage.cost.proxy_unclassified),
            usage.cost.proxy_unclassified.currency
        );
    }
    println!("total cost: {} {}", money_total(&usage.cost), usage.cost.total.currency);
}

fn money_total(cost: &UsageCost) -> String {
    money(&cost.total)
}

fn money(value: &Money) -> String {
    format!("{:.6}", value.micros as f64 / 1_000_000.0)
}

fn parse_access(value: &str) -> Result<AccessList, ValidationError> {
    let value = value.trim().strip_prefix('[').and_then(|value| value.strip_suffix(']')).unwrap_or(value.trim());
    if value.trim().is_empty() {
        return AccessList::new::<[&str; 0], &str>([]);
    }
    let access = AccessList::new(value.split(',').map(str::trim))?;
    access.validate()?;
    Ok(access)
}

fn parse_urls(values: Vec<String>) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let urls: Vec<String> = values
        .into_iter()
        .flat_map(|value| {
            let trimmed = value.trim();
            let trimmed = trimmed.strip_prefix('[').and_then(|list| list.strip_suffix(']')).unwrap_or(trimmed);
            // Commas are legal URL characters. Only a comma introducing another absolute
            // HTTP URL separates entries; paired list brackets must not eat an IPv6 suffix.
            let mut start = 0;
            let mut urls = Vec::new();
            for (index, _) in trimmed.match_indices(',') {
                let next = trimmed[index + 1..].trim_start();
                if next.get(..7).is_some_and(|prefix| prefix.eq_ignore_ascii_case("http://"))
                    || next.get(..8).is_some_and(|prefix| prefix.eq_ignore_ascii_case("https://"))
                {
                    urls.push(trimmed[start..index].trim().to_owned());
                    start = index + 1;
                }
            }
            if !trimmed[start..].trim().is_empty() {
                urls.push(trimmed[start..].trim().to_owned());
            }
            urls
        })
        .collect();
    if urls.is_empty() { Err("at least one URL is required".into()) } else { Ok(urls) }
}

fn normalize_list(values: Vec<String>) -> Vec<String> {
    values
        .into_iter()
        .map(|value| value.trim().trim_start_matches('[').trim_end_matches(']').trim().to_owned())
        .filter(|value| !value.is_empty())
        .collect()
}

fn cli_date(value: &str) -> Result<NaiveDate, String> {
    NaiveDate::parse_from_str(value, "%d-%m-%Y").map_err(|_| "expected a valid DD-MM-YYYY date".into())
}

fn setup_event(event: &silicon_browser::setup::SetupEvent) -> &'static str {
    match event {
        silicon_browser::setup::SetupEvent::Checking => "checking the local browser controller",
        silicon_browser::setup::SetupEvent::InstallingCli => "installing the local browser controller",
        silicon_browser::setup::SetupEvent::Ready(_) => "the local browser controller is ready",
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use silicon_browser::{Request, Response, Transport};

    use super::*;

    #[derive(Default)]
    struct FlushWriter {
        bytes: Vec<u8>,
        flushes: usize,
    }

    impl Write for FlushWriter {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.bytes.extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            self.flushes += 1;
            Ok(())
        }
    }

    #[derive(Default)]
    struct SetupMeTransport(Mutex<Vec<Request>>);

    impl Transport for SetupMeTransport {
        fn send(&self, request: Request) -> Result<Response, silicon_browser::Error> {
            let allowed =
                request.bearer.as_deref() == Some("jwt.allowed.signature") && request.url.ends_with("/api/v1/me");
            self.0.lock().unwrap().push(request);
            if allowed {
                Ok(Response {
                    status: 200,
                    body: serde_json::to_vec(&Envelope::new(Identity {
                        id: "11111111-1111-4111-8111-111111111113".into(),
                        name: "Silicon".into(),
                        kind: IdentityKind::Silicon,
                        tags: vec![],
                        verified_aliases: Vec::new(),
                    }))
                    .unwrap(),
                })
            } else {
                Ok(Response {
                    status: 403,
                    body: serde_json::to_vec(&ApiErrorEnvelope::new("forbidden", "token cannot access identity"))
                        .unwrap(),
                })
            }
        }
    }

    #[test]
    fn rejected_request_does_not_adopt_concurrent_setup_with_the_same_public_name() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("state");
        State::update(&home, |state| {
            state.backend_url = "http://127.0.0.1:1".into();
            state.identity_id = Some("reused-name".into());
            state.set_tokens(
                "jwt.other_principal.signature".into(),
                Some("sar_other_principal".into()),
                Some("2099-01-01T00:00:00Z".into()),
            );
        })
        .unwrap();
        let request = silicon_browser::Request {
            method: silicon_browser::Method::Post,
            url: "http://127.0.0.1:1/api/v1/sessions".into(),
            bearer: Some("jwt.old_principal.signature".into()),
            body: None,
            idempotency_key: None,
        };
        let error =
            recover_rejected_access(&home, "http://127.0.0.1:1", Some("reused-name"), None, &request).unwrap_err();
        assert!(error.to_string().contains("credentials changed after"));
        assert_eq!(State::load(&home).unwrap().stored_token(), Some("jwt.other_principal.signature"));
    }

    #[test]
    fn rejected_request_adopts_an_already_refreshed_token_only_in_the_same_login_generation() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("state");
        State::update(&home, |state| {
            state.backend_url = "http://127.0.0.1:1".into();
            state.identity_id = Some("11111111-1111-4111-8111-111111111114".into());
            state.credential_generation = Some("generation".into());
            state.set_tokens("jwt.new.signature".into(), Some("sar_new".into()), Some("2099-01-01T00:00:00Z".into()));
        })
        .unwrap();
        let request = silicon_browser::Request {
            method: silicon_browser::Method::Get,
            url: "http://127.0.0.1:1/api/v1/profiles".into(),
            bearer: Some("jwt.old.signature".into()),
            body: None,
            idempotency_key: None,
        };
        assert_eq!(
            recover_rejected_access(
                &home,
                "http://127.0.0.1:1",
                Some("11111111-1111-4111-8111-111111111114"),
                Some("generation"),
                &request
            )
            .unwrap()
            .as_deref(),
            Some("jwt.new.signature")
        );
        assert!(
            recover_rejected_access(
                &home,
                "http://127.0.0.1:1",
                Some("11111111-1111-4111-8111-111111111114"),
                Some("previous-login"),
                &request
            )
            .is_err()
        );
    }

    /// Test group: access arguments accept both documented brackets and plain comma lists.
    #[test]
    fn access_list_cli_shape_is_normalized() {
        assert_eq!(parse_access("[c:alice,si:bot]").unwrap().as_slice(), ["@c:alice", "@si:bot"]);
        assert_eq!(parse_access("[@c:alice,@si:bot,growth]").unwrap().as_slice(), ["@c:alice", "@si:bot", "growth"]);
        assert_eq!(parse_access("@c:alice,growth").unwrap().as_slice(), ["@c:alice", "growth"]);
        assert_eq!(
            parse_access("550e8400-e29b-41d4-a716-446655440000").unwrap().as_slice(),
            ["@550e8400-e29b-41d4-a716-446655440000"]
        );
        assert_eq!(parse_access("c:dora.acme,@si:bot.acme").unwrap().as_slice(), ["@c:dora.acme", "@si:bot.acme"]);
        for invalid in ["c:ab", "si:Bad", "@si:has.two.dots"] {
            assert!(parse_access(invalid).unwrap_err().to_string().contains("3–30"));
        }
        assert!(parse_access("[@c:alice,]").is_err());
    }

    /// Test group: fetch accepts bracketed, comma-separated, and repeated URL inputs in order.
    #[test]
    fn fetch_urls_preserve_cli_order() {
        let urls = parse_urls(vec!["[https://a.test,https://b.test]".into(), "https://c.test".into()]).unwrap();
        assert_eq!(urls, ["https://a.test", "https://b.test", "https://c.test"]);
    }

    /// Test group: all documented top-level grammar branches parse.
    /// Test group: URL-list convenience preserves legal URL punctuation and IPv6 hosts.
    #[test]
    fn fetch_urls_preserve_commas_and_ipv6_literals() {
        let urls = parse_urls(vec![
            "https://example.test/a,b?fields=name,id".into(),
            "http://[::1]".into(),
            "[http://[::1], https://example.test/a,b]".into(),
            "https://a.test,HTTPS://b.test".into(),
        ])
        .unwrap();
        assert_eq!(
            urls,
            [
                "https://example.test/a,b?fields=name,id",
                "http://[::1]",
                "http://[::1]",
                "https://example.test/a,b",
                "https://a.test",
                "HTTPS://b.test",
            ]
        );
    }

    #[test]
    fn documented_commands_parse() {
        for args in [
            vec!["browser", "profile", "ls"],
            vec!["browser", "proxy", "ls"],
            vec!["browser", "session", "new", "p1", "--name", "n", "--description", "d", "--ttl", "30m"],
            vec!["browser", "session", "new", "--incognito", "--name", "n", "--description", "d"],
            vec!["browser", "session", "live", "s1"],
            vec![
                "browser",
                "recording",
                "ls",
                "--filter",
                "profile:p1 -> for:@11111111-1111-4111-8111-111111111111 -> name:market* -> description:^research -> is:shared",
            ],
            vec!["browser", "recording", "request", "s1"],
            vec!["browser", "recording", "rm", "s1"],
            vec!["browser", "usage", "show", "s1"],
            vec!["browser", "search", "query"],
            vec!["browser", "fetch", "https://example.com"],
            vec!["browser", "report-bug", "--title", "broken", "--details", "steps and output", "--pr", "owner/repo#1"],
            vec!["browser", "run", "s1", "fill @e1 'hello world'", "--json"],
        ] {
            Cli::try_parse_from(args).unwrap();
        }
    }

    /// Test group: flags after the run command belong byte-for-byte to agent-browser, while
    /// Silicon Browser's JSON mode remains available before the subcommand.
    #[test]
    fn run_flags_are_not_consumed_as_global_cli_flags() {
        let cli = Cli::try_parse_from(["browser", "run", "s1", "snapshot", "--json", "--full-page"]).unwrap();
        assert!(!cli.json);
        let Some(Command::Run(args)) = cli.command else {
            panic!("expected run arguments");
        };
        assert_eq!(args.session_id, "s1");
        assert_eq!(args.command, "snapshot");
        assert_eq!(args.flags, ["--json", "--full-page"]);

        let cli = Cli::try_parse_from(["browser", "--json", "run", "s1", "snapshot"]).unwrap();
        assert!(cli.json);
        let Some(Command::Run(args)) = cli.command else {
            panic!("expected run arguments");
        };
        assert!(args.flags.is_empty());
    }

    /// Test group: every streamed event flushes both terminal streams before the callback returns.
    #[test]
    fn run_events_are_flushed_immediately() {
        let mut stdout = FlushWriter::default();
        let mut stderr = FlushWriter::default();
        write_run_event(&mut stdout, &mut stderr, &RunEvent::Stdout { chunk: "ready".into() }, false).unwrap();
        assert_eq!(stdout.bytes, b"ready");
        assert_eq!(stdout.flushes, 1);
        assert_eq!(stderr.flushes, 1);
    }

    /// Test group: `browser run` preserves ordinary agent-browser process status
    /// codes while invalid/out-of-range statuses remain a generic failure.
    #[test]
    fn runner_exit_status_is_preserved() {
        assert_eq!(error_exit_code(&RunnerExit(7)), 7);
        assert_eq!(error_exit_code(&RunnerExit(255)), 255);
        assert_eq!(error_exit_code(&RunnerExit(0)), 1);
        assert_eq!(error_exit_code(&RunnerExit(256)), 1);
    }

    /// Test group: exchanging under setup overrides stores the issuer with the
    /// rotating credential so the next process can refresh against the correct endpoint.
    #[test]
    fn exchanged_credentials_persist_their_backend_binding() {
        let directory = tempfile::tempdir().unwrap();
        let home = directory.path().join("sb");
        let mut state = State::update(&home, |state| {
            state.backend_url = "https://old.example".into();
        })
        .unwrap();
        state.backend_url = "https://new.example".into();
        let auth = serde_json::from_value(serde_json::json!({
            "access_token": "jwt.new.signature", "refresh_token": "sar_new",
            "expires_at": "2030-03-17T17:46:40Z",
            "identity": {"id":"11111111-1111-4111-8111-111111111111","name":"Silicon","kind":"silicon"},
            "services": ["session"]
        }))
        .unwrap();
        apply_auth_session(&mut state, &home, auth).unwrap();
        let saved = State::load(&home).unwrap();
        assert_eq!(saved.backend_url, "https://new.example");
        assert_eq!(saved.stored_token(), Some("jwt.new.signature"));
        assert_eq!(saved.refresh_token(), Some("sar_new"));
    }

    /// Test group: endpoint overrides only affect the in-memory invocation snapshot.
    #[test]
    fn runtime_overrides_do_not_change_persisted_defaults() {
        let directory = tempfile::tempdir().unwrap();
        let home = directory.path().join("sb");
        State::update(&home, |state| {
            state.backend_url = "https://stored.example".into();
        })
        .unwrap();
        let mut runtime = State::load(&home).unwrap();
        runtime.backend_url = "https://once.example".into();
        let persisted = State::load(&home).unwrap();
        assert_eq!(runtime.backend_url, "https://once.example");
        assert_eq!(persisted.backend_url, "https://stored.example");
    }

    /// Test group: missing or malformed stored expiry is treated as unsafe whenever refresh state
    /// exists, rather than silently using an access token forever.
    #[test]
    fn malformed_or_missing_expiry_requires_refresh() {
        let mut state = State::default();
        state.set_tokens("jwt.old.signature".into(), Some("sar_old".into()), None);
        assert!(needs_refresh(&state));
        state.token_expires_at = Some("not-a-timestamp".into());
        assert!(needs_refresh(&state));
        state.token_expires_at = Some((chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339());
        assert!(needs_refresh(&state));
        state.identity_id = Some("old:tos".into());
        assert!(needs_refresh(&state));
        state.identity_id = Some("11111111-1111-4111-8111-111111111112".into());
        assert!(!needs_refresh(&state));
    }

    /// Test group: setup remains the credential-recovery path after a stored refresh fails, while
    /// an explicit environment credential is always left authoritative for that invocation.
    #[test]
    fn setup_replaces_missing_or_unrefreshable_stored_auth() {
        assert!(setup_needs_initial_exchange(false, false, false));
        assert!(setup_needs_initial_exchange(false, true, true));
        assert!(!setup_needs_initial_exchange(false, true, false));
        assert!(!setup_needs_initial_exchange(true, false, true));
    }

    /// Test group: setup distinguishes the two Silicon Accounts token families locally so
    /// an unknown credential is never tried as either bearer or exchange input.
    #[test]
    fn setup_environment_token_families_are_explicit() {
        assert_eq!(setup_environment_token_kind("slt_single-use").unwrap(), SetupEnvironmentTokenKind::ShortLived);
        assert_eq!(setup_environment_token_kind("jwt.access.signature").unwrap(), SetupEnvironmentTokenKind::Access);
        assert!(setup_environment_token_kind("sat_not-supported-here").is_err());
        assert!(setup_environment_token_kind("unknown").is_err());
    }

    #[test]
    fn managed_run_fallback_is_actionable() {
        assert!(MANAGED_RUN_HELP.contains("browser run {sessionid}"));
        assert!(MANAGED_RUN_HELP.contains("navigate"));
        assert!(MANAGED_RUN_HELP.contains("interact"));
        assert!(MANAGED_RUN_HELP.contains("browser setup"));
    }

    /// Setup verifies the credential with the API before installing the controller.
    #[test]
    fn setup_identity_validation_rejects_invalid_credentials() {
        let transport = Arc::new(SetupMeTransport::default());
        let allowed = Client::with_transport(
            "https://backend.example",
            Auth::new("jwt.allowed.signature").unwrap(),
            transport.clone(),
        )
        .unwrap();
        assert_eq!(validate_setup_client(&allowed).unwrap().id, "11111111-1111-4111-8111-111111111113");

        let denied = Client::with_transport(
            "https://backend.example",
            Auth::new("jwt.test.signature").unwrap(),
            transport.clone(),
        )
        .unwrap();
        let error = validate_setup_client(&denied).unwrap_err();
        assert!(error.to_string().contains("token cannot access identity"));

        let requests = transport.0.lock().unwrap();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0].bearer.as_deref(), Some("jwt.allowed.signature"));
        assert_eq!(requests[1].bearer.as_deref(), Some("jwt.test.signature"));
    }

    /// Test group: service discovery is local and preserves the compact documented verbs.
    #[test]
    fn service_verbs_do_not_need_authentication() {
        let cli = Cli::try_parse_from(["browser", "session"]).unwrap();
        assert!(print_service_verbs(cli.command.as_ref().unwrap(), false).unwrap());
        let cli = Cli::try_parse_from(["browser", "search", "q"]).unwrap();
        assert!(!print_service_verbs(cli.command.as_ref().unwrap(), false).unwrap());
    }
}
