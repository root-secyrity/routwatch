use clap::{Parser, Subcommand};
use routwatch::app::{App, InputKind, PresetSaved, Tab, View};
use routwatch::capabilities;
use routwatch::config;
use routwatch::config_snapshot;
use routwatch::error::ApiError;
use routwatch::headless;
use routwatch::model::{DnsInfo, Snapshot};
use routwatch::router::{bands, parse, HuaweiClient};
use routwatch::theme::{GraphStyle, Theme};
use routwatch::ui;
use routwatch::worker::{self, Cmd as WorkerCmd, Ev};
use routwatch::write::{self, WriteIntent, WriteState};
use routwatch::{completion, record};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use ratatui::Terminal;

/// Every section `Tab::parse` accepts, in tab order. Kept in one place so the
/// help cannot advertise a shorter list than the tool answers to;
/// `the_tab_help_names_every_section_it_accepts` holds the two together.
const TAB_HELP: &str =
    "Start on a tab: dashboard, bands, traffic, network, clients, sms, device, dns, signal, align";

/// Printed whenever the firmware's own `dhcpsdns_display` flag says the LAN DHCP
/// DNS page does not exist: a write there is ignored, so the CLI says so up front.
const DNS_NOT_EDITABLE: &str =
    "support: LAN DHCP DNS is not configurable on this firmware (dhcpsdns_display=0)";

#[derive(Parser)]
#[command(
    name = "routwatch",
    version,
    about = "Huawei LTE/5G CPE manager in the terminal",
    long_about = "A terminal manager for Huawei CPEs: live signal, traffic, clients, bands and DNS. \
                  Writes (bands, DNS) are confirmed and verified by reading the router back; \
                  reads are headless too (`snapshot`, `doctor`, `ping`)."
)]
struct Cli {
    /// Path to config.toml (default: $XDG_CONFIG_HOME/routwatch/config.toml)
    #[arg(long, global = true, value_name = "PATH")]
    config: Option<PathBuf>,

    /// Write a default config file (mode 0600) and exit
    #[arg(long)]
    generate_config: bool,

    /// Read the password from stdin instead of the credential ladder
    #[arg(long, global = true)]
    password_stdin: bool,

    /// Colour theme: terminal (default), dark, ocean, solarized, dracula,
    /// nord, sky, paper, or auto (follow the running desktop's theme).
    /// Aliases: system/ansi = terminal, light/minimal = paper
    #[arg(long, global = true)]
    theme: Option<String>,

    /// View: full, gauges, lite, dense
    #[arg(long, global = true)]
    view: Option<String>,

    /// Graph style: braille (the default) or ascii; dots and bars were retired
    #[arg(long, global = true)]
    graph: Option<String>,

    /// Include serial, IMEI, WAN IP and client identities in `e` reports
    #[arg(long, global = true)]
    report_identity: bool,

    #[arg(long, global = true, help = TAB_HELP)]
    tab: Option<String>,

    /// Let the TUI write to the router: applying a band set, deleting a
    /// message, marking one read. Every write still asks for confirmation
    /// first and is verified by reading the router back
    #[arg(long)]
    allow_write: bool,

    /// Hide serial, IMEI, MACs, WAN IP and client names in every command that
    /// prints router data, and the servers and names of `dns --measure`, so
    /// the output can be pasted in a public issue
    #[arg(long, global = true)]
    redact: bool,

    /// Print a shell completion script and exit (bash|zsh|fish)
    #[arg(long, global = true, value_name = "SHELL")]
    completion: Option<String>,

    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Print one live sample and exit
    Snapshot {
        /// Machine-readable JSON
        #[arg(long)]
        json: bool,
        /// Dump raw XML responses instead of parsing
        #[arg(long)]
        raw: bool,
        /// With --raw, print every PROBE endpoint, not the first eight
        #[arg(long)]
        all: bool,
    },
    /// Read-only audit: remote management, DNS in use, admin surface
    Privacy {
        /// Machine-readable JSON
        #[arg(long)]
        json: bool,
        /// Print the raw XML of every probed endpoint (contains device data)
        #[arg(long)]
        raw: bool,
        /// Record these answers as the baseline a later --diff compares against
        #[arg(long)]
        save: bool,
        /// Read twice and report the answers that moved away from the baseline
        #[arg(long, conflicts_with = "save")]
        diff: bool,
        /// Keep reading every SECS and print a line when a drift settles
        #[arg(long, value_name = "SECS", conflicts_with_all = ["save", "diff"])]
        watch: Option<u64>,
    },
    /// Record what this firmware answers per endpoint, and read it back
    Capabilities {
        /// Machine-readable JSON
        #[arg(long)]
        json: bool,
        /// Read every probe endpoint now and update the matrix (read-only)
        #[arg(long)]
        probe: bool,
    },
    /// The serving cells this machine has read, newest first (no ranking)
    Cells {
        #[command(subcommand)]
        action: CellsCmd,
    },
    /// Compare one cell with itself before and after a logged event (no network)
    Compare {
        /// The event id, `KIND-UNIXTIME`, as `cells changes` prints it
        #[arg(long, value_name = "ID")]
        around: String,
        /// Seconds on each side of the event (default 1800)
        #[arg(long, value_name = "SECS")]
        window: Option<u64>,
        /// Machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Print this machine's ledger against the month budget (no network)
    Budget {
        /// Machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Fingerprint the settings, and diff them without storing a value
    Config {
        #[command(subcommand)]
        op: ConfigCmd,
    },
    /// Incidents derived from the logs: evidence, never a cause
    Incidents {
        #[command(subcommand)]
        op: IncidentsCmd,
    },
    /// One incident as a document that can be pasted into an issue
    Report {
        /// The incident id from `incidents list`
        #[arg(long, value_name = "ID")]
        incident: String,
        /// Hide every detail line (an error string can carry an address)
        #[arg(long)]
        redact: bool,
    },
    /// Health check in netwatch's doctor --json shape
    Doctor {
        /// Machine-readable JSON
        #[arg(long)]
        json: bool,
        /// Contact the router (reachability, auth, endpoint capabilities)
        #[arg(long)]
        live: bool,
    },
    /// Bands: read them, or apply a selection
    Bands {
        /// A subcommand: `advise` reads the logs and changes nothing
        #[command(subcommand)]
        op: Option<BandsCmd>,
        /// Print every LTE band the device supports, with its mask
        #[arg(long)]
        list: bool,
        /// Machine-readable JSON
        #[arg(long)]
        json: bool,
        /// Comma-separated LTE bands to apply (e.g. 1,3,5)
        #[arg(long, value_name = "LIST")]
        set: Option<String>,
        /// Network mode for --set: auto, 4g, 5g
        #[arg(long, default_value = "auto")]
        mode: String,
        /// NR option when --mode 5g: nsa, sa, both
        #[arg(long)]
        option: Option<String>,
        /// Print the XML that would be sent, change nothing
        #[arg(long)]
        dry_run: bool,
        /// Permit the write from a non-interactive command
        #[arg(long)]
        allow_write: bool,
        /// Send even when the router already reports this exact mask
        /// (used once per firmware to prove the write path; resets the radio)
        #[arg(long)]
        force: bool,
        /// Keep watching the link after a successful write, for this many
        /// seconds. Nothing is reverted without a `y` on stdin.
        #[arg(long, value_name = "SECS")]
        watch: Option<u64>,
    },
    /// Try band sets, measure each, print a ranked table
    Scan {
        /// Comma separated sets, each set its own argument (e.g. --set 1,3 --set 20,28)
        #[arg(long = "set", value_name = "LIST", required = true)]
        sets: Vec<String>,
        /// Network mode for each set: auto, 4g, 5g
        #[arg(long, default_value = "auto")]
        mode: String,
        /// NR option when --mode 5g: nsa, sa, both
        #[arg(long)]
        option: Option<String>,
        /// Upper bound in seconds for the link to come back before a set is
        /// called no-service. The wait ends as soon as an address returns.
        #[arg(long, default_value_t = 60)]
        settle: u64,
        /// Print the plan and send nothing
        #[arg(long)]
        dry_run: bool,
        /// Permit the band writes from a non-interactive command
        #[arg(long)]
        allow_write: bool,
        /// Confirm the data the speed tests will spend
        #[arg(long)]
        allow_data: bool,
        /// Machine-readable JSON
        #[arg(long)]
        json: bool,
        /// Do not add the runs to the saved speed history
        #[arg(long)]
        no_save: bool,
        /// Measure even when this host's route to the internet does not leave
        /// through the router
        #[arg(long)]
        ignore_route: bool,
    },
    /// DNS servers: read, set or reset (verified write path)
    Dns {
        /// PRIMARY,SECONDARY (IPv4)
        #[arg(long, value_name = "PAIR")]
        set: Option<String>,
        /// Hand DNS back to the DHCP server
        #[arg(long)]
        reset: bool,
        /// Print what would be sent, change nothing
        #[arg(long)]
        dry_run: bool,
        /// Permit the write from a non-interactive command
        #[arg(long)]
        allow_write: bool,
        /// Send even when the device already holds these values
        #[arg(long)]
        force: bool,
        /// Time the DNS server this host uses, without a router session. Queries
        /// are sent only with this flag
        #[arg(long, conflicts_with_all = ["set", "reset", "dry_run", "allow_write", "force"])]
        measure: bool,
        /// The domain name to measure with
        #[arg(long, requires = "measure", default_value = routwatch::network::dns::DNS_TEST_NAME)]
        name: String,
        /// Machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// SMS counters plus one inbox attempt (reports its blocker honestly)
    Sms {
        /// Also try one read of the inbox (the firmware may refuse it)
        #[arg(long)]
        inbox: bool,
        /// Machine-readable JSON
        #[arg(long)]
        json: bool,
        #[command(subcommand)]
        op: Option<SmsCmd>,
    },
    /// Device details including SIM state and the mobile-data switch
    Device {
        /// Machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// List the Wi-Fi radios, or switch one on or off (--allow-write; --dry-run
    /// prints the body only). The write is verified by reading the radios back.
    Wifi {
        /// The radio's index, as the list prints it
        #[arg(long, value_name = "INDEX")]
        radio: Option<String>,
        /// Switch that radio on
        #[arg(long, conflicts_with = "off", requires = "radio")]
        on: bool,
        /// Switch that radio off; its Wi-Fi clients drop
        #[arg(long, requires = "radio")]
        off: bool,
        /// Print the XML that would be sent, change nothing
        #[arg(long)]
        dry_run: bool,
        /// Permit the write from a non-interactive command
        #[arg(long)]
        allow_write: bool,
        /// Machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Restart the router - destructive, needs --allow-write; --dry-run prints only
    Restart {
        /// Print what would be sent, restart nothing
        #[arg(long)]
        dry_run: bool,
        /// Permit the restart from a non-interactive command
        #[arg(long)]
        allow_write: bool,
    },
    /// Ping a host from this machine (local ping, not the router's)
    Ping {
        /// Host name or address to ping
        host: String,
        /// Echo requests to send
        #[arg(long, default_value_t = 3)]
        count: u32,
        /// Machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Dump every probed endpoint (raw XML by default, --json for a full document)
    Dump {
        /// Where --json writes the document (default: routwatch-dump.json here)
        #[arg(long, value_name = "FILE")]
        out: Option<PathBuf>,
        /// One JSON document: parsed snapshot + every raw response
        #[arg(long)]
        json: bool,
        /// Replace an existing output file (default: refuse)
        #[arg(long)]
        force: bool,
    },
    /// One document to paste in a public issue when asking for a model to be
    /// supported: capabilities, endpoint field names, redacted snapshot
    Share {
        /// Where to write it (default: routwatch-share-<unix>.md)
        #[arg(long, value_name = "FILE")]
        out: Option<PathBuf>,
    },
    /// One sample for scripts (--json) or a status bar (--waybar)
    Status {
        /// Flat one-line JSON for scripts
        #[arg(long)]
        json: bool,
        /// Waybar custom-module payload: text, tooltip, class, percentage
        #[arg(long)]
        waybar: bool,
    },
    /// Download/upload test from this host through the CPE (plain HTTP)
    Speedtest {
        /// Machine-readable JSON (the plan, with --dry-run)
        #[arg(long)]
        json: bool,
        /// Print the plan and exit without sending a byte
        #[arg(long)]
        dry_run: bool,
        /// Confirm the data this run will spend
        #[arg(long)]
        allow_data: bool,
        /// Skip the upload
        #[arg(long)]
        download_only: bool,
        /// Download from this URL instead of the default
        #[arg(long, value_name = "URL")]
        download_url: Option<String>,
        /// Upload to this URL instead of the default
        #[arg(long, value_name = "URL")]
        upload_url: Option<String>,
        /// Time cap for the run, in seconds (clamped as the TUI clamps it)
        #[arg(long)]
        seconds: Option<u64>,
        /// Download cap in MB (clamped as the TUI clamps it)
        #[arg(long)]
        max_mb: Option<u64>,
        /// Upload cap in MB (clamped as the TUI clamps it)
        #[arg(long)]
        upload_mb: Option<u64>,
        /// Do not add this run to the saved speed history
        #[arg(long)]
        no_save: bool,
        /// List the saved speed runs and exit (no network)
        #[arg(long)]
        history: bool,
    },
    /// Ask the network for a new WAN address
    Ip {
        #[command(subcommand)]
        action: IpAction,
    },
    /// The radio side of an antenna decision, from the saved logs (no network)
    Antenna {
        #[command(subcommand)]
        action: AntennaAction,
    },
    /// Saved long-term history
    History {
        /// Signal rows (no network)
        #[arg(long)]
        signal: bool,
        /// Machine-readable JSON
        #[arg(long)]
        json: bool,
        /// Rows to print
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// Sample the router into a recording file (.rwr, one frame per line)
    Record {
        /// Destination file (default: $XDG_DATA_HOME/routwatch/recordings/<unix-time>.rwr, the Unix seconds at start)
        #[arg(long, value_name = "FILE")]
        out: Option<PathBuf>,
        /// Drop frames older than this once, when a --count run ends (30d, 12h, 90m, 45s); a run stopped with Ctrl-C keeps every frame
        #[arg(long, default_value = "30d")]
        keep: String,
        /// Seconds between samples
        #[arg(long, default_value_t = 2)]
        interval: u64,
        /// Stop after N samples (default: run until Ctrl-C)
        #[arg(long)]
        count: Option<u64>,
    },
    /// Replay a recording: an interactive TUI, or --json for the frames
    Replay {
        /// The .rwr recording to play
        file: PathBuf,
        /// Print the frames as JSON instead of playing them
        #[arg(long)]
        json: bool,
        /// Playback multiplier (4 = four samples per second of wall time)
        #[arg(long, default_value_t = 4)]
        speed: u64,
    },
    /// Render one frame to stdout (no TTY needed) - review the layout anywhere
    Preview {
        /// WIDTHxHEIGHT, e.g. 100x30
        #[arg(long, default_value = "100x30")]
        size: String,
        /// Render from a saved snapshot JSON instead of contacting the router
        #[arg(long, value_name = "FILE")]
        fixture: Option<PathBuf>,
        /// Render the speed history panel from a saved JSONL ledger (review
        /// only: nothing is written back)
        #[arg(long, value_name = "FILE")]
        history_fixture: Option<PathBuf>,
        /// Render the SMS and Device panes from a saved DeviceExtras JSON
        /// (review only: nothing is written back)
        #[arg(long, value_name = "FILE")]
        extras_fixture: Option<PathBuf>,
        /// Render the usage table from a saved usage ledger; needs --fixture,
        /// which on its own shows an empty ledger (review only: nothing is
        /// written back)
        #[arg(long, value_name = "FILE")]
        usage_fixture: Option<PathBuf>,
        /// Layout review: open the apply-confirm modal (sends nothing)
        #[arg(long, hide = true)]
        demo_confirm: bool,
        /// Layout review: open the settings overlay
        #[arg(long, hide = true)]
        demo_settings: bool,
        /// Layout review: open the first SMS message in the detail pane
        /// (sends nothing)
        #[arg(long, hide = true)]
        demo_open: bool,
        /// Fill the signal and throughput charts with N synthetic samples
        /// (review only: nothing is read from the router and nothing is written)
        #[arg(long, value_name = "N", default_value_t = 0)]
        demo_history: usize,
        /// Feed the Align tab from a sweep CSV (at_ms,sinr_db,pci,...) instead
        /// of the read the preview took. Hidden because the tab reads the
        /// router in normal use, and a file has no place in the help text a
        /// user reads; it needs --fixture, and nothing is written.
        #[arg(long, value_name = "FILE", hide = true)]
        align_fixture: Option<PathBuf>,
        /// Use only the first N sweep rows, so one frame shows one phase;
        /// absent means the whole file
        #[arg(long, value_name = "N", hide = true)]
        align_rows: Option<usize>,
        /// Emit real ANSI colours instead of plain symbols - for README
        /// screenshots and for checking a theme without a terminal
        #[arg(long)]
        ansi: bool,
    },
}

#[derive(Subcommand)]
enum SmsCmd {
    /// List one inbox page; every row is printed whole (no clipping)
    List {
        /// inbox, outbox or draft
        #[arg(long, default_value = "inbox", value_name = "FOLDER")]
        folder: String,
        /// Machine-readable JSON
        #[arg(long)]
        json: bool,
        /// Stop after this many rows
        #[arg(long, value_name = "N")]
        limit: Option<u32>,
        /// Page number, 1-based
        #[arg(long, default_value_t = 1)]
        page: u32,
    },
    /// Print one message body in full, exactly as the device stored it
    Read {
        /// The value of the message's Index field
        index: String,
        /// Machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Delete messages - destructive, needs --allow-write and --yes
    Delete {
        /// Indexes to delete, one per argument (or pass --all)
        indexes: Vec<String>,
        /// Delete every message in the inbox
        #[arg(long)]
        all: bool,
        /// Permit the delete from a non-interactive command
        #[arg(long)]
        allow_write: bool,
        /// Confirm the delete; without it the command prints the plan only
        #[arg(long)]
        yes: bool,
        /// Print the plan and send nothing
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand)]
enum CellsCmd {
    /// Print the recorded cells, newest first (reads the file, no network)
    List {
        /// Machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Print the logged cell changes, newest first (reads the log, no network)
    Changes {
        /// Machine-readable JSON
        #[arg(long)]
        json: bool,
        /// Keep the last SECS of the log, counted back from its newest row
        #[arg(long, value_name = "SECS")]
        window: Option<u64>,
    },
}

#[derive(Subcommand)]
enum BandsCmd {
    /// Advice from the logs: what the evidence supports, and what it cannot
    Advise {
        /// Machine-readable JSON
        #[arg(long)]
        json: bool,
        /// Window into the signal log, in seconds
        #[arg(long, value_name = "SECS")]
        window: Option<u64>,
        /// Rows in the window needed before any advice is offered
        #[arg(long, value_name = "N")]
        min_rows: Option<usize>,
        /// A file holding `scan --json` output: the only source of set advice
        #[arg(long, value_name = "FILE")]
        scans: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum ConfigCmd {
    /// Read the settings now and store fingerprints of them
    Snapshot {
        /// Machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Read twice, then report the settings that moved since a snapshot
    Diff {
        /// A snapshot path, or `latest` for the newest one on disk
        #[arg(long, value_name = "FILE", default_value = "latest")]
        against: String,
        /// Machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Every snapshot on disk, oldest first
    List {
        /// Machine-readable JSON
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum IncidentsCmd {
    /// Every incident the logs support, newest last
    List {
        /// Machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// One incident and the rows behind it
    Show {
        /// The incident id from `incidents list`
        id: String,
        /// Machine-readable JSON
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum AntennaAction {
    /// Whether another antenna would change what this cell gives, from the saved
    /// logs (no network, no write)
    Worth {
        /// Window to judge, in seconds
        #[arg(long, default_value_t = routwatch::antenna::WINDOW_SECS)]
        window: u64,
        /// Machine-readable JSON
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum IpAction {
    /// Drop the data connection, bring it back, and watch for the address
    Renew {
        /// Permit the renew from a non-interactive command
        #[arg(long)]
        allow_write: bool,
        /// Machine-readable JSON
        #[arg(long)]
        json: bool,
        /// Cap on the wait for an address, in seconds (a ceiling, not a duration)
        #[arg(long, default_value_t = 60)]
        settle: u64,
    },
}

fn main() {
    // Die quietly on a closed pipe (`routwatch snapshot | head`) instead of
    // panicking with "failed printing to stdout".
    #[cfg(unix)]
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(e) => {
            // `--help` and `--version` are successes; every other parse failure
            // is the documented usage failure (exit 3), not clap's default 2
            // which this project uses for network errors.
            let ok = matches!(
                e.kind(),
                clap::error::ErrorKind::DisplayHelp | clap::error::ErrorKind::DisplayVersion
            );
            let _ = e.print();
            std::process::exit(if ok { 0 } else { 3 });
        }
    };
    let code = match run(cli) {
        Ok(()) => 0,
        Err(e) => {
            // Quiet errors already told the user what happened.
            if !e.to_string().is_empty() {
                // Not `eprintln!`: the error may be the one a vanished
                // terminal produced, and printing into it must not replace the
                // real exit code with a panic.
                let _ = writeln!(std::io::stderr(), "routwatch: {e}");
            }
            e.exit_code()
        }
    };
    std::process::exit(code);
}

fn run(cli: Cli) -> Result<(), ApiError> {
    if let Some(shell) = cli.completion.clone() {
        return completion::print(&shell);
    }

    if cli.generate_config {
        let path = config::generate(cli.config.clone())?;
        println!("config written: {}", path.display());
        return Ok(());
    }

    let cfg_path = config::config_path(cli.config.clone())?;
    // The family validates this flag (`Invalid theme. Use: …`) rather than
    // silently dropping to `dark`, so a typo is visible instead of mysterious.
    if let Some(name) = &cli.theme {
        if let Err(e) = routwatch::theme::validate(name) {
            return Err(ApiError::Config(e));
        }
    }
    // Writing to the radio and spending data are the two ways `scan` can hurt.
    // The flag is answered before any config read, so a machine that was never
    // set up gets the same sentence instead of a missing-config error.
    if let Some(Cmd::Scan {
        dry_run,
        allow_write,
        allow_data,
        ..
    }) = &cli.cmd
    {
        if !dry_run && !allow_write {
            eprintln!("scan applies band sets: pass --allow-write, or --dry-run to see the plan");
            return Err(ApiError::Quiet(3));
        }
        if !dry_run && !allow_data {
            eprintln!("scan spends data: pass --allow-data, or --dry-run to see the plan");
            return Err(ApiError::Quiet(3));
        }
    }

    // Offline commands must work without a config file; everything that talks
    // to the router keeps the strict loader (and its 0600 check). `scan
    // --dry-run` prints a plan and touches nothing, so it belongs here;
    // `ip renew` does not, because it really writes.
    // A renew drops the link for a few seconds: it is a write, and the flag is
    // answered before any config read so a machine never set up hears the rule.
    if let Some(Cmd::Ip {
        action: IpAction::Renew { allow_write, .. },
    }) = &cli.cmd
    {
        if !allow_write {
            eprintln!("ip renew switches the data connection off and on: pass --allow-write");
            return Err(ApiError::Quiet(3));
        }
    }
    // A radio write drops that radio's clients: answered before any config read,
    // like the other writes, so the rule is the same on a machine never set up.
    if let Some(Cmd::Wifi {
        on,
        off,
        dry_run,
        allow_write,
        ..
    }) = &cli.cmd
    {
        if (*on || *off) && !dry_run && !allow_write {
            eprintln!(
                "wifi switches a radio and its clients drop: pass --allow-write, or --dry-run to see the body"
            );
            return Err(ApiError::Quiet(3));
        }
    }
    let offline = matches!(
        cli.cmd,
        Some(Cmd::Preview { .. })
            | Some(Cmd::Replay { .. })
            | Some(Cmd::Speedtest { .. })
            | Some(Cmd::History { .. })
            | Some(Cmd::Cells { .. })
            | Some(Cmd::Compare { .. })
            | Some(Cmd::Budget { .. })
            | Some(Cmd::Antenna { .. })
            | Some(Cmd::Scan { dry_run: true, .. })
            | Some(Cmd::Incidents { .. })
            | Some(Cmd::Report { .. })
            // A ping runs on this machine and reads no router data.
            | Some(Cmd::Ping { .. })
            // So does a DNS measurement; every other `dns` form logs in.
            | Some(Cmd::Dns { measure: true, .. })
            // The flags that reach the router keep the strict loader.
            | Some(Cmd::Doctor { live: false, .. })
            | Some(Cmd::Capabilities { probe: false, .. })
            // `config list` reads the snapshots on disk; the config operations
            // that log in keep the strict loader.
            | Some(Cmd::Config {
                op: ConfigCmd::List { .. },
            })
    );
    let cfg = if offline {
        config::load_or_default(cli.config.clone())?
    } else {
        config::load(cli.config.clone())?
    };

    // Captured before the match moves `cli.cmd`: replay needs to build an App.
    let ui_opts = UiOpts {
        theme: cli.theme.clone(),
        view: cli.view.clone(),
        graph: cli.graph.clone(),
        tab: cli.tab.clone(),
        config_path: cli.config.clone(),
    };

    match cli.cmd {
        None => {
            let mut app = build_app(&cli, &cfg)?;
            app.dns.router = router_to_ask(cfg_path.exists(), &cfg.router.ip);
            let stdin_password = read_stdin_password(cli.password_stdin)?;
            let password = read_password(&cfg, stdin_password.as_deref())?;
            run_tui(app, cfg, password)
        }
        Some(Cmd::Privacy {
            json,
            raw,
            save,
            diff,
            watch,
        }) => {
            if let Some(secs) = watch {
                return privacy_watch(&cfg, cli.password_stdin, secs);
            }
            if save || diff {
                return privacy_baseline(&cfg, cli.password_stdin, json, save);
            }
            let mut client = connect(&cfg, cli.password_stdin)?;
            let audit = routwatch::privacy::Audit::collect(&mut client);
            let bodies: Vec<(&'static str, String)> = if raw {
                // Same probe list the audit read, so the two cannot drift apart.
                routwatch::router::endpoints::PRIVACY
                    .iter()
                    .filter_map(|spec| {
                        client
                            .raw(spec.path)
                            .ok()
                            .map(|body| (spec.path, routwatch::scrub::scrub_xml(&body)))
                    })
                    .collect()
            } else {
                Vec::new()
            };
            client.logout();
            if json {
                println!("{}", serde_json::to_string_pretty(&audit).unwrap());
            } else {
                for c in &audit.checks {
                    println!("{:<14} {:<11} {}", c.name, c.state.as_str(), c.detail);
                }
            }
            if raw {
                eprintln!("raw: endpoint XML with serial, IMEI, MACs and host names replaced by <redacted>");
                for (path, body) in &bodies {
                    eprintln!("\n##### {path} #####\n{}", body.trim());
                }
            }
            Ok(())
        }
        Some(Cmd::Capabilities { json, probe }) => {
            let path = capabilities::capabilities_path()
                .ok_or_else(|| ApiError::Config("no data directory: set XDG_DATA_HOME".into()))?;
            let store = if probe {
                let mut client = connect(&cfg, cli.password_stdin)?;
                // The key is the firmware build, so an answer from another build
                // is never read as a fact about this one.
                let firmware = parse::parse_device(&client.get("device/information")?)
                    .software
                    .unwrap_or_else(|| "unknown".into());
                let results = routwatch::router::endpoints::probe_all(&mut client);
                client.logout();
                let store = capabilities::CapabilityStore::from_probe(
                    &firmware,
                    record::now_unix(),
                    &results,
                );
                capabilities::save(&path, &store)
                    .map_err(|e| ApiError::Config(format!("{}: {e}", path.display())))?;
                store
            } else {
                match capabilities::load(&path).map_err(ApiError::Config)? {
                    Some(store) => store,
                    None => {
                        if json {
                            println!("{{\"measured\": false}}");
                        } else {
                            println!(
                                "no matrix yet: run `routwatch capabilities --probe` to read one"
                            );
                        }
                        return Ok(());
                    }
                }
            };
            if json {
                println!("{}", serde_json::to_string_pretty(&store).unwrap());
            } else {
                for (path, entry) in &store.entries {
                    let mark = match (entry.code, entry.status) {
                        (Some(code), _) => format!("code {code}"),
                        (_, Some(status)) => format!("http {status}"),
                        _ => String::new(),
                    };
                    println!("{:<36} {:<11} {}", path, entry.state.as_str(), mark);
                }
                let [answered, refused, not_served, untested] = store.counts();
                println!(
                    "\n{answered} answered, {refused} refused, {not_served} not served, {untested} untested"
                );
                println!(
                    "firmware {}, measured at {} (unix)",
                    store.firmware, store.measured_at
                );
            }
            Ok(())
        }
        Some(Cmd::Config { op }) => {
            let dir = config_snapshot::dir().ok_or_else(|| {
                ApiError::Config("no data directory: set XDG_DATA_HOME".to_string())
            })?;
            match op {
                ConfigCmd::Snapshot { json } => {
                    let mut client = connect(&cfg, cli.password_stdin)?;
                    let snap = config_snapshot::collect(&mut client, record::now_unix())?;
                    client.logout();
                    let before =
                        config_snapshot::latest(&dir).and_then(|p| config_snapshot::load(&p).ok());
                    let path = config_snapshot::save(&dir, &snap)
                        .map_err(|e| ApiError::Config(format!("{}: {e}", dir.display())))?;
                    if let Some(before) = before {
                        log_config_change(&before, &snap);
                    }
                    if json {
                        let out = serde_json::json!({
                            "path": path.display().to_string(),
                            "at_unix": snap.at_unix,
                            "firmware": snap.firmware,
                            "fields": snap.fields.len(),
                            "presence_only": snap.secrets.len(),
                            "refused": snap.refused.keys().cloned().collect::<Vec<_>>(),
                        });
                        println!("{}", serde_json::to_string_pretty(&out).unwrap());
                    } else {
                        println!(
                            "snapshot saved: {} ({} fields, {} presence-only, {} refused) firmware {}",
                            path.display(),
                            snap.fields.len(),
                            snap.secrets.len(),
                            snap.refused.len(),
                            snap.firmware
                        );
                    }
                    Ok(())
                }
                ConfigCmd::Diff { against, json } => {
                    let base_path = if against == "latest" {
                        config_snapshot::latest(&dir)
                    } else {
                        Some(PathBuf::from(&against))
                    }
                    .ok_or_else(|| {
                        ApiError::Usage(format!(
                            "no snapshot in {}: run `routwatch config snapshot` first",
                            dir.display()
                        ))
                    })?;
                    let before = config_snapshot::load(&base_path)
                        .map_err(|e| ApiError::Config(format!("{}: {e}", base_path.display())))?;
                    let mut client = connect(&cfg, cli.password_stdin)?;
                    let first = config_snapshot::collect(&mut client, record::now_unix())?;
                    std::thread::sleep(Duration::from_secs(SETTLE_SECS));
                    let second = config_snapshot::collect(&mut client, record::now_unix())?;
                    client.logout();
                    let (settled, unsettled) = config_snapshot::settle(&first, &second);
                    let mut report = config_snapshot::diff_skipping(&before, &settled, &unsettled);
                    report.unsettled = unsettled.len();
                    if json {
                        let rows: Vec<_> = report
                            .rows
                            .iter()
                            .map(|r| serde_json::json!({"class": r.class.as_str(), "field": r.key}))
                            .collect();
                        let out = serde_json::json!({
                            "baseline": base_path.display().to_string(),
                            "baseline_at_unix": before.at_unix,
                            "firmware_before": before.firmware,
                            "firmware_now": settled.firmware,
                            "firmware_changed": report.firmware_changed,
                            "unsettled": report.unsettled,
                            "drift": rows,
                        });
                        println!("{}", serde_json::to_string_pretty(&out).unwrap());
                    } else if report.firmware_changed {
                        println!(
                            "firmware changed since the baseline ({} -> {}): field changes are not compared across builds",
                            before.firmware, settled.firmware
                        );
                    } else if report.rows.is_empty() {
                        println!(
                            "no drift: {} fields still read as the snapshot taken at {} (unix) recorded{}",
                            settled.fields.len(),
                            before.at_unix,
                            if report.unsettled > 0 {
                                format!("; {} unsettled readings left out", report.unsettled)
                            } else {
                                String::new()
                            }
                        );
                    } else {
                        for row in &report.rows {
                            println!("{:<19} {}", row.class.as_str(), row.key);
                        }
                        println!(
                            "{} change(s) against the snapshot taken at {} (unix)",
                            report.rows.len(),
                            before.at_unix
                        );
                    }
                    if report.drifted() {
                        Err(ApiError::Quiet(1))
                    } else {
                        Ok(())
                    }
                }
                ConfigCmd::List { json } => {
                    let paths = config_snapshot::list(&dir);
                    if json {
                        let rows: Vec<_> = paths
                            .iter()
                            .filter_map(|p| config_snapshot::load(p).ok())
                            .map(|s| {
                                serde_json::json!({
                                    "at_unix": s.at_unix,
                                    "firmware": s.firmware,
                                    "fields": s.fields.len(),
                                    "presence_only": s.secrets.len(),
                                    "refused": s.refused.len(),
                                })
                            })
                            .collect();
                        println!("{}", serde_json::to_string_pretty(&rows).unwrap());
                    } else if paths.is_empty() {
                        println!(
                            "no snapshots in {}: run `routwatch config snapshot`",
                            dir.display()
                        );
                    } else {
                        for path in paths {
                            match config_snapshot::load(&path) {
                                Ok(s) => println!(
                                    "{:<12} firmware {:<16} {} fields",
                                    s.at_unix,
                                    s.firmware,
                                    s.fields.len()
                                ),
                                Err(e) => println!("{} unreadable: {e}", path.display()),
                            }
                        }
                    }
                    Ok(())
                }
            }
        }
        Some(Cmd::Incidents { op }) => {
            let mut list = incidents_now();
            if cli.redact {
                list = list.iter().map(routwatch::incidents::redacted).collect();
            }
            match op {
                IncidentsCmd::List { json } => {
                    if json {
                        println!("{}", serde_json::to_string_pretty(&list).unwrap());
                    } else if list.is_empty() {
                        println!("no incidents: the logs hold no fault rows");
                    } else {
                        for inc in &list {
                            println!(
                                "{:<22} {:<22} {:>4} rows  {:<6} {}",
                                inc.id,
                                inc.window(),
                                inc.evidence,
                                confidence_word(inc.confidence),
                                inc.kind.title()
                            );
                            if let Some(c) = &inc.caveat {
                                println!("  note: {c}");
                            }
                        }
                    }
                }
                IncidentsCmd::Show { id, json } => {
                    let inc = routwatch::incidents::find(&list, &id).ok_or_else(|| {
                        ApiError::Usage(format!(
                            "no incident with id {id}; run `routwatch incidents list`"
                        ))
                    })?;
                    if json {
                        println!("{}", serde_json::to_string_pretty(inc).unwrap());
                    } else {
                        println!("{} · {}", inc.id, inc.kind.title());
                        println!(
                            "window {} · {} rows · {}",
                            inc.window(),
                            inc.evidence,
                            confidence_word(inc.confidence)
                        );
                        for line in &inc.lines {
                            println!("  {line}");
                        }
                        match &inc.caveat {
                            Some(c) => println!("\n{c}"),
                            None => println!(
                                "\nNo cause is named: the logs record what answered, not why."
                            ),
                        }
                    }
                }
            }
            Ok(())
        }
        Some(Cmd::Report { incident, redact }) => {
            let list = incidents_now();
            let inc = routwatch::incidents::find(&list, &incident).ok_or_else(|| {
                ApiError::Usage(format!(
                    "no incident with id {incident}; run `routwatch incidents list`"
                ))
            })?;
            print!(
                "{}",
                routwatch::incidents::markdown(inc, redact || cli.redact)
            );
            Ok(())
        }
        Some(Cmd::Doctor { json, live }) => {
            let stdin_password = read_stdin_password(cli.password_stdin)?;
            let report = headless::doctor(
                &cfg,
                &cfg_path.display().to_string(),
                live,
                stdin_password.as_deref(),
            );
            if json {
                println!("{}", serde_json::to_string_pretty(&report).unwrap());
            } else {
                println!("scope: {}", report.scope);
                for c in &report.capabilities {
                    println!("  {:<34} {:<12} {}", c.id, c.state, c.detail);
                }
            }
            // Only the core capabilities decide the exit code: a firmware that
            // lacks an optional endpoint is still a healthy router.
            if let Some(failed) = crate::headless::first_core_failure(&report.capabilities) {
                let detail = failed.detail.trim_start_matches("network: ").to_string();
                return Err(match failed.id.as_str() {
                    "reachability" => ApiError::Network(detail),
                    "auth" => ApiError::Auth(detail),
                    _ => ApiError::Config(detail),
                });
            }
            Ok(())
        }
        Some(Cmd::Status { json, waybar }) => {
            let snap = match connect(&cfg, cli.password_stdin)
                .and_then(|mut c| headless::collect(&mut c, &cfg.router.ip))
            {
                Ok(s) => Some(s),
                Err(e) => {
                    if waybar {
                        // A bar must always get a document, even when the link is down.
                        let payload = headless::status_waybar(None, Some(&e.to_string()));
                        println!("{}", serde_json::to_string(&payload).unwrap());
                    }
                    return Err(e);
                }
            };
            let mut snap = snap.expect("checked above");
            if cli.redact {
                snap = routwatch::report::redacted(&snap);
            }
            if waybar {
                let payload = headless::status_waybar(Some(&snap), None);
                println!("{}", serde_json::to_string(&payload).unwrap());
            } else if json {
                println!(
                    "{}",
                    serde_json::to_string(&headless::status_json(&snap)).unwrap()
                );
            } else {
                println!(
                    "{}\t{}\t{}",
                    snap.plmn.name,
                    snap.connection.net_type,
                    snap.signal
                        .rsrp_dbm
                        .map(|v| format!("{v:.0} dBm"))
                        .unwrap_or_else(|| "-".to_string())
                );
            }
            Ok(())
        }
        Some(Cmd::Record {
            out,
            keep,
            interval,
            count,
        }) => {
            let keep_secs = record::parse_duration(&keep).map_err(ApiError::Config)?;
            let path = out.unwrap_or_else(|| {
                record::default_dir().join(format!("{}.rwr", record::now_unix()))
            });
            let mut client = connect(&cfg, cli.password_stdin)?;
            let mut written = 0u64;
            let mut failures = 0u32;
            let mut mask = routwatch::report::Redactor::new();
            loop {
                match headless::collect(&mut client, &cfg.router.ip) {
                    Ok(snap) => {
                        let snap = if cli.redact {
                            mask.snapshot(&snap)
                        } else {
                            snap
                        };
                        record::append(&path, &record::RecordFrame::capture(snap))
                            .map_err(|e| ApiError::Usage(format!("recording: {e}")))?;
                        written += 1;
                        failures = 0;
                        eprintln!("recorded {written} → {}", path.display());
                    }
                    Err(e) => {
                        failures += 1;
                        eprintln!("routwatch: sample failed ({e}) - {failures}/3");
                        if failures >= 3 {
                            client.logout();
                            return Err(ApiError::Network(format!(
                                "three samples in a row failed ({e}); giving up after {written} frames"
                            )));
                        }
                    }
                }
                if let Some(limit) = count {
                    if written >= limit {
                        break;
                    }
                }
                std::thread::sleep(std::time::Duration::from_secs(interval.max(1)));
            }
            let kept = record::prune(&path, keep_secs, record::now_unix())
                .map_err(|e| ApiError::Usage(format!("recording: {e}")))?;
            eprintln!("kept {kept} frames in {}", path.display());
            Ok(())
        }
        Some(Cmd::Replay { file, json, speed }) => {
            let frames = record::load(&file)
                .map_err(|e| ApiError::Usage(format!("recording {}: {e}", file.display())))?;
            if frames.is_empty() {
                return Err(ApiError::Usage(format!(
                    "recording {} holds no frames",
                    file.display()
                )));
            }
            if json {
                // Redact before the frames reach stdout: a replay pasted into an
                // issue carries the same hidden values as `snapshot --json --redact`.
                let frames = if cli.redact {
                    redacted_frames(frames)
                } else {
                    frames
                };
                println!("{}", serde_json::to_string(&frames).unwrap());
                return Ok(());
            }
            let mut app = ui_opts.build(&cfg)?;
            replay_pace(&mut app, &frames);
            run_replay(&mut app, frames, speed.max(1), cli.redact)
        }
        Some(Cmd::Snapshot { json, raw, all }) => {
            // A flag that looks like protection and is not is worse than none:
            // the raw XML carries IMEI, serial and MACs in the clear.
            if raw && cli.redact {
                return Err(ApiError::Config(
                    "--redact cannot protect --raw: the raw XML carries IMEI, serial and MACs. \
                     Use `snapshot --json --redact` for the parsed view, or `dump --redact` for \
                     the same endpoints with those values replaced"
                        .into(),
                ));
            }
            let mut client = connect(&cfg, cli.password_stdin)?;
            if raw {
                let take = if all {
                    routwatch::router::endpoints::PROBE.len()
                } else {
                    8
                };
                for spec in routwatch::router::endpoints::PROBE.iter().take(take) {
                    match client.raw(spec.path) {
                        Ok(body) => println!("\n##### {} #####\n{}", spec.path, body.trim()),
                        Err(e) => println!("\n##### {} #####\n<error: {e}>", spec.path),
                    }
                }
                client.logout();
                return Ok(());
            }
            let mut snap = headless::collect(&mut client, &cfg.router.ip)?;
            client.logout();
            // `--redact` exists so the person who owns an unsupported router can
            // paste this in a public issue without leaking who they are.
            if cli.redact {
                snap = routwatch::report::redacted(&snap);
            }
            if json {
                println!("{}", serde_json::to_string_pretty(&snap).unwrap());
            } else {
                print_human(&snap);
            }
            Ok(())
        }
        Some(Cmd::Bands {
            op,
            list,
            json,
            set,
            mode,
            option,
            dry_run,
            allow_write,
            force,
            watch,
        }) => {
            if let Some(BandsCmd::Advise {
                json,
                window,
                min_rows,
                scans,
            }) = op
            {
                return bands_advise(&cfg, cli.password_stdin, json, window, min_rows, scans);
            }
            if watch.is_some() && set.is_none() {
                return Err(ApiError::Usage(
                    "--watch needs --set: there is no write to watch".into(),
                ));
            }
            // The credentials are kept for the watch: a radio restart can drop
            // the session, and the watch has to sign in again by itself.
            let (mut client, creds) = connect_with(&cfg, cli.password_stdin)?;
            if let Some(list_arg) = set {
                let mode_code = bands::mode_code(&mode).ok_or_else(|| {
                    ApiError::Config(format!("unknown mode {mode:?}; use auto, 4g or 5g"))
                })?;
                let selection = bands::parse_list(&list_arg).map_err(ApiError::Config)?;
                let catalog = client
                    .get("net/net-mode-list")
                    .ok()
                    .map(|n| bands::from_net_mode_list(&n));
                let lte_all = catalog.as_ref().and_then(|c| c.lte_all).map(bands::to_hex);
                let network_all = catalog
                    .as_ref()
                    .and_then(|c| c.network_all)
                    .map(bands::to_hex);
                let option_code = match &option {
                    Some(o) => Some(
                        bands::option_code(o)
                            .ok_or_else(|| {
                                ApiError::Config(format!(
                                    "unknown NR option {o:?}; use nsa, sa or both"
                                ))
                            })?
                            .to_string(),
                    ),
                    None => None,
                };
                let payload = bands::resolve(
                    mode_code,
                    &selection,
                    lte_all.as_deref(),
                    network_all.as_deref(),
                    option_code.as_deref(),
                );
                let (current, current_mask) = write::read_mask(&mut client)?;
                println!(
                    "current: mode={} mask 0x{} -> {}",
                    current.network_mode.clone().unwrap_or_else(|| "-".into()),
                    current_mask.clone().unwrap_or_else(|| "-".into()),
                    current_mask
                        .as_deref()
                        .and_then(bands::from_hex)
                        .map(bands::bands_from_mask)
                        .unwrap_or_default()
                        .iter()
                        .map(|b| format!("B{b}"))
                        .collect::<Vec<_>>()
                        .join(",")
                );
                println!(
                    "target:  mode={} mask 0x{} ({})",
                    payload.network_mode,
                    payload.lte_band,
                    selection
                        .iter()
                        .map(|b| format!("B{b}"))
                        .collect::<Vec<_>>()
                        .join(",")
                );
                println!("payload: {}", payload.xml());
                if dry_run {
                    println!("dry-run: nothing was sent");
                    client.logout();
                    return Ok(());
                }
                if !allow_write {
                    client.logout();
                    return Err(ApiError::Config(
                        "refusing to write: pass --allow-write (the TUI needs it too, then y)"
                            .into(),
                    ));
                }
                let intent = WriteIntent::ApplyBands {
                    mode: payload.network_mode.clone(),
                    bands: selection.clone(),
                    mask: payload.lte_band.clone(),
                    option: payload.network_option.clone(),
                };
                let mut progress = |st: WriteState| eprintln!("  {}", st.label());
                let limits = write::VerifyLimits::from_secs(cfg.app.verify_secs);
                let settled = write::apply_bands_with(
                    &mut client,
                    &payload,
                    intent,
                    force,
                    &mut progress,
                    limits,
                );
                if let Some(path) = routwatch::events::path() {
                    let e = routwatch::events::write_verdict(
                        routwatch::record::now_unix(),
                        &settled,
                        "bands",
                    );
                    let _ = routwatch::events::append(&path, &e);
                }
                let undo_payload = bands::BandPayload {
                    network_mode: current
                        .network_mode
                        .clone()
                        .unwrap_or_else(|| "00".to_string()),
                    network_band: network_all
                        .clone()
                        .unwrap_or_else(|| current_mask.clone().unwrap_or_else(|| "0".to_string())),
                    lte_band: current_mask.clone().unwrap_or_else(|| "0".to_string()),
                    network_option: current.network_option.clone(),
                };
                let undo_intent = WriteIntent::ApplyBands {
                    mode: undo_payload.network_mode.clone(),
                    bands: current_mask
                        .as_deref()
                        .and_then(bands::from_hex)
                        .map(bands::bands_from_mask)
                        .unwrap_or_default(),
                    mask: undo_payload.lte_band.clone(),
                    option: undo_payload.network_option.clone(),
                };
                let result = match settled {
                    WriteState::Success { .. } => {
                        println!("result: {}", settled.label());
                        match watch {
                            Some(secs) if secs > 0 => watch_link(
                                &mut client,
                                &creds,
                                Some((&undo_payload, &undo_intent)),
                                cfg.app.verify_secs,
                                secs,
                            ),
                            _ => Ok(()),
                        }
                    }
                    other => {
                        println!("result: {}", other.label());
                        Err(ApiError::WriteFailed(other.label()))
                    }
                };
                // One logout per path: the watch keeps the session open on
                // purpose, and closes it here like every other branch.
                client.logout();
                result
            } else {
                let node = client.get("net/net-mode-list")?;
                let catalog = bands::from_net_mode_list(&node);
                let mode = parse::parse_net_mode(&client.get("net/net-mode")?);
                client.logout();

                if json {
                    let payload = serde_json::json!({
                        "supported": catalog.defs.iter().map(|d| serde_json::json!({
                            "band": d.band, "label": d.label, "mask": format!("{:X}", d.value)
                        })).collect::<Vec<_>>(),
                        "all_bands_mask": catalog.lte_all.map(bands::to_hex),
                        "network_bands_mask": catalog.network_all.map(bands::to_hex),
                        "current": mode,
                        "current_bands": mode.lte_band.as_deref()
                            .and_then(bands::from_hex)
                            .map(bands::bands_from_mask),
                    });
                    println!("{}", serde_json::to_string_pretty(&payload).unwrap());
                } else if list {
                    println!(
                        "device supports {} LTE bands; all-bands mask {}",
                        catalog.defs.len(),
                        catalog
                            .lte_all
                            .map(bands::to_hex)
                            .unwrap_or_else(|| "unknown".into())
                    );
                    for d in &catalog.defs {
                        println!("  {:<5} mask 0x{:X}", d.label, d.value);
                    }
                    if let Some(hex) = &mode.lte_band {
                        let current = bands::from_hex(hex)
                            .map(bands::bands_from_mask)
                            .unwrap_or_default();
                        // Read-back check M3 relies on: the device mask must equal the
                        // mask rebuilt from the band list we derived from it.
                        let rebuilt = bands::mask_from_bands(&current);
                        let verdict = match bands::from_hex(hex) {
                            Some(device) if device == rebuilt => "mask verified".to_string(),
                            Some(device) => format!(
                                "mask mismatch: device 0x{:X} rebuilt 0x{:X}",
                                device, rebuilt
                            ),
                            None => "mask unreadable".to_string(),
                        };
                        println!(
                            "current: mode={} mask 0x{} -> {} ({verdict})",
                            mode.network_mode.unwrap_or_default(),
                            hex,
                            current
                                .iter()
                                .map(|b| format!("B{b}"))
                                .collect::<Vec<_>>()
                                .join(",")
                        );
                    }
                } else {
                    println!("use --list or --json");
                }
                Ok(())
            }
        }
        Some(Cmd::Scan {
            sets,
            mode,
            option,
            settle,
            dry_run,
            json,
            no_save,
            ignore_route,
            ..
        }) => {
            let selection: Vec<Vec<u8>> = sets
                .iter()
                .map(|s| bands::parse_list(s).map_err(ApiError::Config))
                .collect::<Result<_, _>>()?;
            let mode_code = bands::mode_code(&mode).ok_or_else(|| {
                ApiError::Config(format!("unknown mode {mode:?}; use auto, 4g or 5g"))
            })?;
            let option_code = match &option {
                Some(o) => Some(
                    bands::option_code(o)
                        .ok_or_else(|| {
                            ApiError::Config(format!(
                                "unknown NR option {o:?}; use nsa, sa or both"
                            ))
                        })?
                        .to_string(),
                ),
                None => None,
            };
            // The three steps of a set and their ceilings. `settle` and `grace`
            // are ours; the measurement ceiling is the speedtest module's own
            // number, so a change to one of its phases moves the estimate with it.
            let plan = cfg.app.speedtest.clone().sanitised();
            let measure_secs = routwatch::speedtest::worst_case_secs(&plan);
            let per_set = settle + LINK_GRACE.as_secs() + measure_secs;
            let secs = per_set * selection.len() as u64;
            let mb = plan.max_mb * selection.len() as u64;
            let shown: Vec<String> = selection
                .iter()
                .map(|s| s.iter().map(u8::to_string).collect::<Vec<_>>().join(","))
                .collect();
            if dry_run {
                println!("scan: {} sets: {}", selection.len(), shown.join(" | "));
                println!(
                    "time: upper bound {secs} s ({per_set} s per set: --settle {settle} s cap, {} s grace, {measure_secs} s measurement)",
                    LINK_GRACE.as_secs()
                );
                println!("data: upper bound {mb} MB ({} MB per set)", plan.max_mb);
                println!(
                    "each ceiling is an upper bound: the settle wait ends as soon as an address returns, and a measurement that fails early spends less"
                );
                println!(
                    "radius: the measurement is this host's path through the router, not the WAN link alone; a VPN or a second interface in that path makes every row say nothing about the set"
                );
                println!("dry-run: nothing was sent");
                return Ok(());
            }
            // A speed figure from a path that does not leave through the router
            // says nothing about the set under test, so the run stops unless the
            // user says they know the path.
            if !ignore_route {
                let out_dev = route_dev("1.1.1.1");
                let router_dev = route_dev(&cfg.router.ip);
                if let (Some(a), Some(b)) = (&out_dev, &router_dev) {
                    if a != b {
                        return Err(ApiError::Config(format!(
                            "scan measures this host's path: the internet leaves via {a}, while {} is on {b}. A VPN or a second interface sits in the measured path; pass --ignore-route to measure anyway",
                            cfg.router.ip
                        )));
                    }
                }
            }

            let mut client = connect(&cfg, cli.password_stdin)?;
            let catalog = client
                .get("net/net-mode-list")
                .ok()
                .map(|n| bands::from_net_mode_list(&n));
            let lte_all = catalog.as_ref().and_then(|c| c.lte_all).map(bands::to_hex);
            let network_all = catalog
                .as_ref()
                .and_then(|c| c.network_all)
                .map(bands::to_hex);
            // Read before the first write: this is the mask the run returns to.
            let start = write::read_mode(&mut client)?;
            let start_bands = start
                .lte_band
                .as_deref()
                .and_then(bands::from_hex)
                .map(bands::bands_from_mask)
                .unwrap_or_default();
            let snap = headless::collect(&mut client, &cfg.router.ip).ok();
            let radio = routwatch::history::Radio {
                net_type: snap
                    .as_ref()
                    .map(|s| s.connection.net_type.clone())
                    .filter(|s| !s.is_empty()),
                band: None,
                band_at_start: Some(
                    start_bands
                        .iter()
                        .map(|b| format!("B{b}"))
                        .collect::<Vec<_>>()
                        .join(","),
                )
                .filter(|s| !s.is_empty()),
                rsrp_dbm: snap.as_ref().and_then(|s| s.signal.rsrp_dbm),
                rsrq_db: snap.as_ref().and_then(|s| s.signal.rsrq_db),
                sinr_db: snap.as_ref().and_then(|s| s.signal.sinr_db),
            };
            let interrupted = std::sync::atomic::AtomicBool::new(false);
            // Installed before the first write, dropped back to the default once
            // the starting mask is on the radio again.
            let handler: extern "C" fn(libc::c_int) = on_sigint;
            unsafe {
                libc::signal(libc::SIGINT, handler as libc::sighandler_t);
            }
            let (rows, restore_err, applied) = {
                let mut io = LiveScan {
                    client: &mut client,
                    plan: &plan,
                    mode_code: mode_code.to_string(),
                    option: option_code.clone(),
                    lte_all: lte_all.clone(),
                    network_all: network_all.clone(),
                    settle: Duration::from_secs(settle),
                    start: start.clone(),
                    start_bands: start_bands.clone(),
                    last_bands: None,
                    wrote: false,
                    save: !no_save,
                    radio,
                    interrupted: &interrupted,
                };
                let (rows, err) = routwatch::scan::run(&selection, &mut io);
                (rows, err, io.wrote)
            };
            unsafe {
                libc::signal(libc::SIGINT, libc::SIG_DFL);
            }
            client.logout();

            if json {
                println!("{}", serde_json::to_string_pretty(&rows).unwrap());
            } else {
                print_scan_table(&rows);
            }
            if !applied {
                println!("nothing to restore: no set was applied");
            } else if let Some(why) = &restore_err {
                let last = rows
                    .iter()
                    .rev()
                    .find(|r| !matches!(r.outcome, routwatch::scan::Outcome::NotRun));
                let on = last.map(|r| label_of(&r.bands)).unwrap_or_default();
                println!(
                    "bands NOT restored: the router is still on {on}. Run: routwatch bands --set {} --mode {mode_code} --allow-write ({why})",
                    label_of(&start_bands)
                );
                return Err(ApiError::Quiet(1));
            } else {
                println!(
                    "bands restored to the set the run started with ({})",
                    label_of(&start_bands)
                );
            }
            Ok(())
        }
        Some(Cmd::Dns {
            set,
            reset,
            dry_run,
            allow_write,
            force,
            measure,
            name,
            json,
        }) => {
            if measure {
                use routwatch::network::dns;
                let router = router_to_ask(cfg_path.exists(), &cfg.router.ip);
                let list = dns::resolvers_from(std::path::Path::new("/"), router.ok());
                let plan =
                    dns::DnsPlanRun::new(list, router, &name, 53).map_err(ApiError::Usage)?;
                let (text, answered) = measure_dns_cmd(&plan, dns::dns_gate(), json, cli.redact)?;
                println!("{}", text.trim_end());
                return if answered {
                    Ok(())
                } else {
                    Err(ApiError::Network("the DNS server did not answer".into()))
                };
            }
            if reset && set.is_some() {
                return Err(ApiError::Usage(
                    "--set and --reset contradict each other; pass one".into(),
                ));
            }
            // A change answers the flag before it connects, like every other
            // CLI write; the read form and --dry-run still log in to show.
            if (reset || set.is_some()) && !dry_run && !allow_write {
                return Err(ApiError::Config(
                    "refusing to write: pass --allow-write (the TUI needs it too, then y)".into(),
                ));
            }
            let mut client = connect(&cfg, cli.password_stdin)?;
            let doc = client.get_dhcp();
            let editable = client.dhcp_dns_editable();
            let current = doc.as_ref().ok().map(|d| DnsInfo {
                status: d.dns_status.clone(),
                primary: d.primary.clone(),
                secondary: d.secondary.clone(),
                lan_ip: d.dhcp_ip.clone(),
                editable,
            });
            if json {
                println!("{}", serde_json::to_string_pretty(&current).unwrap());
                client.logout();
                return Ok(());
            }
            let (primary, secondary) = match &set {
                Some(raw) => write::parse_dns_pair(raw).map_err(ApiError::Config)?,
                None => (String::new(), String::new()),
            };
            if !reset && set.is_none() {
                if let Some(d) = &current {
                    println!(
                        "dns: status={} primary={} secondary={}",
                        d.status.clone().unwrap_or_else(|| "-".into()),
                        d.primary.clone().unwrap_or_else(|| "-".into()),
                        d.secondary.clone().unwrap_or_else(|| "-".into())
                    );
                }
                if editable == Some(false) {
                    println!("{}", DNS_NOT_EDITABLE);
                }
                println!("use --set PRIMARY,SECONDARY or --reset");
                client.logout();
                return Ok(());
            }
            let doc = match doc {
                Ok(d) => d,
                Err(e) => {
                    client.logout();
                    return Err(ApiError::Config(format!(
                        "cannot read dhcp/settings: the DNS write needs the whole document ({e})"
                    )));
                }
            };
            let plan = match write::plan_dns(&doc, reset, &primary, &secondary) {
                Ok(plan) => plan,
                Err(e) => {
                    client.logout();
                    return Err(ApiError::Usage(e));
                }
            };
            if let Some(d) = &current {
                println!(
                    "current: status={} primary={} secondary={} lan={}",
                    d.status.clone().unwrap_or_else(|| "-".into()),
                    d.primary.clone().unwrap_or_else(|| "-".into()),
                    d.secondary.clone().unwrap_or_else(|| "-".into()),
                    d.lan_ip.clone().unwrap_or_else(|| "-".into())
                );
            }
            if editable == Some(false) {
                println!("{}", DNS_NOT_EDITABLE);
            }
            println!(
                "target:  primary={} secondary={}",
                plan.primary, plan.secondary
            );
            println!("payload: {}", plan.body);
            if dry_run {
                println!("dry-run: nothing was sent");
                client.logout();
                return Ok(());
            }
            if !allow_write {
                client.logout();
                return Err(ApiError::Config(
                    "refusing to write: pass --allow-write (the TUI needs it too, then y)".into(),
                ));
            }
            let intent = if reset {
                WriteIntent::ResetDns
            } else {
                WriteIntent::SetDns {
                    primary: primary.clone(),
                    secondary: secondary.clone(),
                }
            };
            let mut progress = |st: WriteState| eprintln!("  {}", st.label());
            let settled = write::apply_dns(
                &mut client,
                &primary,
                &secondary,
                intent,
                force,
                &mut progress,
            );
            client.logout();
            if let Some(path) = routwatch::events::path() {
                let e = routwatch::events::write_verdict(
                    routwatch::record::now_unix(),
                    &settled,
                    "dns",
                );
                let _ = routwatch::events::append(&path, &e);
            }
            println!("result: {}", settled.label());
            match settled {
                WriteState::Success { .. } => Ok(()),
                other => Err(ApiError::WriteFailed(other.label())),
            }
        }
        Some(Cmd::Sms { inbox, json, op }) => {
            if let Some(op) = op {
                let cfg = cfg.clone();
                return match op {
                    SmsCmd::List {
                        folder,
                        json,
                        limit,
                        page,
                    } => sms_list_cmd(
                        &cfg,
                        cli.password_stdin,
                        &folder,
                        page,
                        limit,
                        json,
                        cli.redact,
                    ),
                    SmsCmd::Read { index, json } => {
                        sms_read_cmd(&cfg, cli.password_stdin, &index, json, cli.redact)
                    }
                    SmsCmd::Delete {
                        indexes,
                        all,
                        allow_write,
                        yes,
                        dry_run,
                    } => sms_delete_cmd(
                        &cfg,
                        cli.password_stdin,
                        &indexes,
                        all,
                        allow_write,
                        yes,
                        dry_run,
                    ),
                };
            }
            let mut client = connect(&cfg, cli.password_stdin)?;
            let counters = client
                .get("sms/sms-count")
                .ok()
                .map(|n| parse::parse_sms_count(&n));
            let attempt = if inbox {
                Some(client.sms_list(1))
            } else {
                None
            };
            client.logout();
            let (messages, error) = match attempt {
                None => (Vec::new(), None),
                Some(Ok(node)) => (parse::parse_sms_list(&node), None),
                Some(Err(e)) => (Vec::new(), Some(format!("{} ({})", e, e.class()))),
            };
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "counters": counters,
                        "inbox_attempted": inbox,
                        "messages": messages,
                        "error": error,
                    }))
                    .unwrap()
                );
            } else {
                match &counters {
                    Some(c) => println!(
                        "counters: inbox {} ({} unread) · outbox {} · draft {} · capacity {}",
                        c.inbox, c.unread, c.outbox, c.draft, c.max
                    ),
                    None => println!("counters: unavailable"),
                }
                match &error {
                    Some(e) => println!(
                        "inbox: blocked - {e}\n        read them at http://192.168.8.1 → SMS"
                    ),
                    None if inbox => println!("inbox: {} messages readable", messages.len()),
                    None => println!("inbox: not attempted (pass --inbox)"),
                }
            }
            // A requested inbox that the firmware refused is a failure the caller
            // must see in the exit code, even though the counters succeeded.
            if inbox && error.is_some() {
                return Err(ApiError::Quiet(1));
            }
            Ok(())
        }
        Some(Cmd::Wifi {
            radio,
            on,
            off,
            dry_run,
            allow_write: _,
            json,
        }) => {
            let mut client = connect(&cfg, cli.password_stdin)?;
            let (radios, inner) = match client.get_wifi_switch() {
                Ok(doc) => doc,
                Err(e) => {
                    client.logout();
                    return Err(e);
                }
            };
            if !on && !off {
                client.logout();
                if json {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&serde_json::json!({ "radios": radios }))
                            .unwrap()
                    );
                } else if radios.is_empty() {
                    println!("wifi: the router lists no radios");
                } else {
                    for r in &radios {
                        let state = match r.enabled {
                            Some(true) => "on",
                            Some(false) => "off",
                            None => "not reported",
                        };
                        println!("{:<9} {state}", r.label());
                    }
                }
                return Ok(());
            }
            // clap requires --radio with --on or --off.
            let index = radio.unwrap_or_default();
            let plan = match write::plan_wifi(&inner, &index, on) {
                Ok(plan) => plan,
                Err(e) => {
                    client.logout();
                    return Err(ApiError::Usage(e));
                }
            };
            if !json {
                println!("payload: {}", plan.body);
            }
            if dry_run {
                client.logout();
                if json {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&serde_json::json!({
                            "radio": index,
                            "on": on,
                            "dry_run": true,
                            "payload": plan.body,
                        }))
                        .unwrap()
                    );
                } else {
                    println!("dry-run: nothing was sent");
                }
                return Ok(());
            }
            let on_now = radios.iter().filter(|r| r.enabled == Some(true)).count();
            let target_on = radios
                .iter()
                .any(|r| r.index == index && r.enabled == Some(true));
            let intent = WriteIntent::SetWifi {
                index: index.clone(),
                on,
                last_on: !on && target_on && on_now == 1,
            };
            let mut progress = |st: WriteState| eprintln!("  {}", st.label());
            let settled = write::apply_wifi(
                &mut client,
                &index,
                on,
                intent,
                write::VerifyLimits::from_secs(cfg.app.verify_secs),
                std::thread::sleep,
                &mut progress,
            );
            client.logout();
            if let Some(path) = routwatch::events::path() {
                let e = routwatch::events::write_verdict(
                    routwatch::record::now_unix(),
                    &settled,
                    "wifi",
                );
                let _ = routwatch::events::append(&path, &e);
            }
            let ok = matches!(settled, WriteState::Success { .. });
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "radio": index,
                        "on": on,
                        "ok": ok,
                        "result": settled.label(),
                    }))
                    .unwrap()
                );
            } else {
                println!("result: {}", settled.label());
            }
            if ok {
                Ok(())
            } else {
                Err(ApiError::WriteFailed(settled.label()))
            }
        }
        Some(Cmd::Device { json }) => {
            let mut client = connect(&cfg, cli.password_stdin)?;
            let device = client
                .get("device/information")
                .ok()
                .map(|n| parse::parse_device(&n))
                .map(|d| {
                    if cli.redact {
                        routwatch::report::redacted_device(&d)
                    } else {
                        d
                    }
                });
            let pin = client.pin_status().ok().map(|n| parse::parse_pin(&n));
            let data = client
                .mobile_data_switch()
                .ok()
                .map(|n| parse::parse_mobile_data(&n));
            client.logout();
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "device": device,
                        "pin": pin,
                        "mobile_data": data,
                    }))
                    .unwrap()
                );
            } else {
                if let Some(d) = &device {
                    println!(
                        "device: {} · {} · wan {} · uptime {}",
                        d.name.clone().unwrap_or_default(),
                        d.software.clone().unwrap_or_default(),
                        d.wan_ip.clone().unwrap_or_default(),
                        d.uptime_secs.map(|u| format!("{u}s")).unwrap_or_default()
                    );
                }
                if let Some(p) = &pin {
                    println!(
                        "sim: state {} · pin {} · retries {} / puk {}{}",
                        p.sim_state_label(),
                        p.pin_state.clone().unwrap_or_default(),
                        p.pin_retries.clone().unwrap_or_default(),
                        p.puk_retries.clone().unwrap_or_default(),
                        if p.locked() {
                            "  ⚠ waiting for a PIN"
                        } else {
                            ""
                        }
                    );
                }
                if let Some(md) = data {
                    println!("mobile data: {}", if md { "on" } else { "off" });
                }
            }
            Ok(())
        }
        Some(Cmd::Restart {
            dry_run,
            allow_write,
        }) => {
            println!("payload: {}", HuaweiClient::restart_payload());
            if dry_run {
                println!("dry-run: nothing was sent");
                return Ok(());
            }
            if !allow_write {
                return Err(ApiError::Config(
                    "refusing to restart: pass --allow-write after confirming nobody is using the link".into(),
                ));
            }
            let mut client = connect(&cfg, cli.password_stdin)?;
            let result = client.restart();
            client.logout();
            match result {
                Ok(_) => {
                    println!("restart accepted - the router will drop the link for ~60s");
                    Ok(())
                }
                Err(e) => Err(e),
            }
        }
        Some(Cmd::Speedtest {
            json,
            dry_run,
            allow_data,
            download_only,
            download_url,
            upload_url,
            seconds,
            max_mb,
            upload_mb,
            no_save,
            history,
        }) => {
            if history {
                let Some(p) = routwatch::history::path() else {
                    eprintln!("no data dir; nothing to list");
                    return Ok(());
                };
                let l = routwatch::history::load(&p);
                if let Some(w) = &l.warn {
                    eprintln!("{w}");
                }
                if l.rows.is_empty() {
                    println!("no saved speed runs");
                    return Ok(());
                }
                if json {
                    // The saved rows already have a shape (the file they came
                    // from); --json prints that shape instead of a second table.
                    let rows = serde_json::to_string_pretty(&l.rows)
                        .map_err(|e| ApiError::Usage(format!("history: {e}")))?;
                    println!("{rows}");
                    return Ok(());
                }
                println!(
                    "{:<10} {:>12} {:>12} {:>6} {:>7} {:<9} host",
                    "age", "down", "up", "idle", "loaded", "status"
                );
                let now = routwatch::app::unix_now();
                for e in &l.rows {
                    println!(
                        "{:<10} {:>12} {:>12} {:>6} {:>7} {:<9} {}",
                        routwatch::ui::widgets::dur(now.saturating_sub(e.ended_unix)),
                        routwatch::ui::widgets::bitrate(e.download_bps),
                        routwatch::ui::widgets::bitrate(e.upload_bps),
                        e.ping_idle_ms
                            .map(|v| format!("{v:.0}"))
                            .unwrap_or_else(|| "-".into()),
                        e.ping_loaded_ms
                            .map(|v| format!("{v:.0}"))
                            .unwrap_or_else(|| "-".into()),
                        e.status.label(),
                        e.ping_host.as_deref().unwrap_or("-"),
                    );
                }
                return Ok(());
            }
            let mut plan = cfg.app.speedtest.clone();
            if let Some(v) = download_url {
                plan.download_url = v;
            }
            if let Some(v) = upload_url {
                plan.upload_url = v;
            }
            if let Some(v) = seconds {
                plan.duration_secs = v;
            }
            if let Some(v) = max_mb {
                plan.max_mb = v;
            }
            if let Some(v) = upload_mb {
                plan.upload_mb = v;
            }
            if download_only {
                plan.download_only = true;
            }
            // The same clamp the TUI applies, so a CLI typo costs a retry.
            let plan = plan.sanitised();
            if dry_run {
                if json {
                    println!("{}", serde_json::to_string_pretty(&plan).unwrap());
                } else {
                    println!(
                        "speedtest: {} s, max {} MB down, {} MB up (download only: {})\n  down {}\n  up   {}",
                        plan.duration_secs,
                        plan.max_mb,
                        plan.upload_mb,
                        plan.download_only,
                        plan.download_url,
                        plan.upload_url
                    );
                }
                return Ok(());
            }
            if !allow_data {
                // The same rule as a write: name the flag instead of spending
                // data because the command was typed without thinking.
                eprintln!(
                    "speedtest spends data: pass --allow-data to run it, or --dry-run to see the plan"
                );
                return Err(ApiError::Quiet(3));
            }
            let started = std::time::Instant::now();
            let r = routwatch::speedtest::run(
                &plan,
                &std::sync::atomic::AtomicBool::new(false),
                |_| {},
            )
            .map_err(ApiError::Network)?;
            if !no_save {
                if let Some(p) = routwatch::history::path() {
                    // The CLI does not ping, so the row carries no ping figures:
                    // a saved row describes what was actually measured.
                    let entry = routwatch::history::Entry::from_result(
                        &r,
                        &plan,
                        routwatch::history::Source::Cli,
                        None,
                        routwatch::history::Pings::default(),
                        started.elapsed().as_millis() as u64,
                        routwatch::app::unix_now(),
                    );
                    match routwatch::history::append(&p, &entry) {
                        Ok(()) => eprintln!("saved to {}", p.display()),
                        Err(e) => eprintln!("not saved: {e}"),
                    }
                }
            }
            if json {
                println!("{}", serde_json::to_string_pretty(&r).unwrap());
            } else {
                println!(
                    "download {:.1} Mbps · upload {:.1} Mbps · ttfb {:.0} ms",
                    r.download_bps / 1e6,
                    r.upload_bps / 1e6,
                    r.ttfb_ms
                );
                if let Some(note) = &r.note {
                    println!("note: {note}");
                }
            }
            Ok(())
        }
        Some(Cmd::Ip {
            action: IpAction::Renew { json, settle, .. },
        }) => {
            let mut client = connect(&cfg, cli.password_stdin)?;
            let limits = routwatch::write::VerifyLimits::from_secs(settle);
            let out = routwatch::write::renew_ip(&mut client, limits, std::thread::sleep);
            client.logout();
            // The log takes the verdict and how long it took, never the address:
            // a WAN IP in a tracked-adjacent file is the leak this project bans.
            if let Some(path) = routwatch::events::path() {
                let (outcome, detail) = match &out {
                    routwatch::write::RenewOutcome::Changed { secs, .. } => {
                        ("changed", Some(format!("{secs} s")))
                    }
                    routwatch::write::RenewOutcome::Unchanged { secs, .. } => {
                        ("unchanged", Some(format!("{secs} s")))
                    }
                    routwatch::write::RenewOutcome::LinkDown { .. } => ("link down", None),
                    routwatch::write::RenewOutcome::NoAddress { attempts, .. } => {
                        ("no address", Some(format!("{attempts} reads")))
                    }
                };
                let _ = routwatch::events::append(
                    &path,
                    &routwatch::events::renew_settled(
                        routwatch::record::now_unix(),
                        outcome,
                        detail,
                    ),
                );
            }
            if json {
                let v = match &out {
                    routwatch::write::RenewOutcome::Changed {
                        before,
                        after,
                        secs,
                    } => serde_json::json!({
                        "outcome": "changed", "before": before, "after": after, "secs": secs
                    }),
                    routwatch::write::RenewOutcome::Unchanged { ip, secs } => serde_json::json!({
                        "outcome": "unchanged", "ip": ip, "secs": secs
                    }),
                    routwatch::write::RenewOutcome::LinkDown { why } => serde_json::json!({
                        "outcome": "link down", "why": why
                    }),
                    routwatch::write::RenewOutcome::NoAddress { attempts, last_err } => {
                        serde_json::json!({
                            "outcome": "no address", "attempts": attempts, "last_err": last_err
                        })
                    }
                };
                println!("{}", serde_json::to_string_pretty(&v).unwrap());
            } else {
                match &out {
                    routwatch::write::RenewOutcome::Changed {
                        before,
                        after,
                        secs,
                    } => {
                        println!("before: {before}");
                        println!("after:  {after} (changed after {secs} s)");
                    }
                    routwatch::write::RenewOutcome::Unchanged { ip, secs } => {
                        println!("before: {ip}");
                        println!("after:  {ip} (unchanged after {secs} s: the ISP kept the lease)");
                    }
                    routwatch::write::RenewOutcome::LinkDown { why } => {
                        println!("the data connection is still off ({why})");
                        println!(
                            "the router still answers on its LAN address. Run: routwatch ip renew --allow-write,"
                        );
                        println!("or switch the mobile data connection on from the router page.");
                    }
                    routwatch::write::RenewOutcome::NoAddress { attempts, last_err } => {
                        let why = last_err
                            .clone()
                            .unwrap_or_else(|| "the device answered without an address".into());
                        println!(
                            "the data connection is on but no address came back in {attempts} reads: {why}"
                        );
                    }
                }
            }
            match out.exit_code() {
                0 => Ok(()),
                code => Err(ApiError::Quiet(code)),
            }
        }
        Some(Cmd::Antenna {
            action: AntennaAction::Worth { window, json },
        }) => {
            let now = routwatch::app::unix_now();
            let rows = match routwatch::signal_history::path() {
                Some(p) => {
                    let l = routwatch::signal_history::load(&p);
                    if let Some(w) = &l.warn {
                        eprintln!("antenna: {w}");
                    }
                    l.rows
                }
                None => Vec::new(),
            };
            let speed = match routwatch::history::path() {
                Some(p) => routwatch::history::load(&p).rows,
                None => Vec::new(),
            };
            let report = routwatch::antenna::antenna_worth(&rows, &speed, now, window);
            if json {
                println!("{}", serde_json::to_string_pretty(&report).unwrap());
            } else {
                print!("{}", routwatch::antenna::table(&report));
            }
            Ok(())
        }
        Some(Cmd::History {
            signal,
            json,
            limit,
        }) => {
            if !signal {
                eprintln!(
                    "history: only the signal log is saved so far: pass --signal (speed runs are `speedtest --history`)"
                );
                return Err(ApiError::Quiet(3));
            }
            let Some(p) = routwatch::signal_history::path() else {
                eprintln!("history: this platform has no data directory, so no log is kept");
                return Err(ApiError::Quiet(2));
            };
            let l = routwatch::signal_history::load(&p);
            if let Some(w) = &l.warn {
                eprintln!("history: {w}");
            }
            let rows: Vec<routwatch::signal_history::Row> =
                l.rows.iter().rev().take(limit).rev().cloned().collect();
            if json {
                println!("{}", serde_json::to_string_pretty(&rows).unwrap());
            } else if rows.is_empty() {
                println!("no signal rows yet: they are written by every command that collects");
            } else {
                print!("{}", routwatch::signal_history::table(&rows));
            }
            Ok(())
        }
        Some(Cmd::Cells {
            action: CellsCmd::List { json },
        }) => {
            let Some(p) = routwatch::cells::cells_path() else {
                eprintln!("cells: this platform has no data directory, so no catalog is kept");
                return Err(ApiError::Quiet(2));
            };
            let (records, warn) = routwatch::cells::read_records(&p);
            if let Some(w) = &warn {
                eprintln!("{w}");
            }
            if json {
                println!("{}", serde_json::to_string_pretty(&records).unwrap());
            } else {
                print!("{}", routwatch::cells::cells_table(&records));
            }
            Ok(())
        }
        Some(Cmd::Cells {
            action: CellsCmd::Changes { json, window },
        }) => {
            let Some(p) = routwatch::events::path() else {
                eprintln!("cells changes: this platform has no data directory, so no log is kept");
                return Err(ApiError::Quiet(2));
            };
            let loaded = routwatch::events::load(&p);
            if let Some(warn) = &loaded.warn {
                eprintln!("{}: {warn}", p.display());
            }
            if loaded.damaged > 0 {
                eprintln!(
                    "{}: {} damaged line(s) skipped",
                    p.display(),
                    loaded.damaged
                );
            }
            let rows = routwatch::cells::change_rows(&loaded, window);
            if json {
                println!("{}", serde_json::to_string_pretty(&rows).unwrap());
            } else {
                print!("{}", routwatch::cells::changes_table(&rows));
            }
            Ok(())
        }
        Some(Cmd::Compare {
            around,
            window,
            json,
        }) => {
            // Three local logs and nothing else: no client is built, so the
            // router is never asked.
            let mut src = routwatch::incidents::Source::load();
            // The window maths and the smear both read time forward; the loader
            // keeps file order, which a log written by hand may not.
            src.signal.sort_by_key(|r| r.at_unix);
            let Some(event) = src
                .events
                .iter()
                .find(|e| format!("{}-{}", e.kind, e.at_unix) == around)
            else {
                eprintln!(
                    "compare: {around} is not in the current event log (it keeps its last {} rows)",
                    routwatch::events::KEEP
                );
                return Err(ApiError::Usage(
                    "compare: no such event in the log".to_string(),
                ));
            };
            let neighbours: Vec<u64> = src
                .events
                .iter()
                .filter(|e| e.at_unix != event.at_unix)
                .map(|e| e.at_unix)
                .collect();
            let window_secs = window.unwrap_or(routwatch::compare::WINDOW_SECS);
            // The smear is read off the window around the event, never off the
            // whole log: an overnight hole outside it must not mute the day.
            let smear_ms = routwatch::incidents::smear_in_window(
                &src.signal.iter().map(|r| r.at_unix).collect::<Vec<_>>(),
                event.at_unix.saturating_sub(window_secs),
                event.at_unix.saturating_add(window_secs),
            );
            let input = routwatch::compare::CompareInput {
                event,
                signal: &src.signal,
                speed: &src.speed,
                neighbours: &neighbours,
                window_secs,
                smear_ms,
            };
            let c = routwatch::compare::compare(&input);
            if json {
                println!("{}", serde_json::to_string_pretty(&c).unwrap());
            } else {
                print!("{}", routwatch::compare::summary(&c));
            }
            Ok(())
        }
        Some(Cmd::Budget { json }) => {
            // The ledger and the config file only: no client is built, so the
            // router is never asked and nothing is written.
            let cfg_path = config::config_path(ui_opts.config_path.clone())?;
            let report = routwatch::usage::budget_report_at(
                &routwatch::usage::load(&routwatch::usage::path()),
                cfg.app.budget_gb,
                !cfg_path.exists(),
                routwatch::record::now_unix(),
            );
            if json {
                println!("{}", serde_json::to_string_pretty(&report).unwrap());
            } else {
                print!("{}", routwatch::usage::burn_text(&report));
            }
            Ok(())
        }
        Some(Cmd::Ping { host, count, json }) => {
            use routwatch::network::probe;
            probe::validate_target(&host).map_err(ApiError::Usage)?;
            let mut cmd = std::process::Command::new("ping");
            cmd.args(worker::ping_args(count, &host)).env("LC_ALL", "C");
            // One second per echo plus the `-W` wait for the last reply and
            // slack for the tool to start; past it the process is killed.
            let deadline = std::time::Duration::from_secs(u64::from(count) + 2 + 5);
            let output =
                probe::run_bounded(cmd, deadline, &std::sync::atomic::AtomicBool::new(false));
            if let Some(e) = &output.spawn_error {
                return Err(ApiError::Config(format!(
                    "cannot run ping: {e} - install iputils-ping (Debian/Ubuntu) or iputils (Arch/Fedora)"
                )));
            }
            if output.ended == routwatch::network::ProbeState::TimedOut {
                return Err(ApiError::Network(format!(
                    "ping did not finish in {} s",
                    deadline.as_secs()
                )));
            }
            let text = output.text();
            let outcome = worker::parse_ping(&host, &text);
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "host": outcome.host,
                        "sent": outcome.sent,
                        "received": outcome.received,
                        "loss_pct": outcome.loss_pct,
                        "avg_ms": outcome.avg_ms,
                        "ok": outcome.ok,
                    }))
                    .unwrap()
                );
            } else {
                println!("{host}: {}", outcome.detail);
                if let Some(avg) = outcome.avg_ms {
                    println!("rtt avg {avg:.1} ms");
                }
            }
            if outcome.ok {
                Ok(())
            } else {
                Err(ApiError::Network(outcome.detail))
            }
        }
        Some(Cmd::Share { out }) => {
            let stdin_password = read_stdin_password(cli.password_stdin)?;
            let password = read_password(&cfg, stdin_password.as_deref())?;
            let mut client = HuaweiClient::new(&cfg.router.ip, cfg.app.timeout_ms);
            client.login(&cfg.router.username, &password)?;

            // What the firmware answers, decided by the same code `doctor` uses.
            let report = headless::doctor(
                &cfg,
                &cfg_path.display().to_string(),
                true,
                stdin_password.as_deref(),
            );
            // Field names only: the values of identity tags are dropped here.
            let mut lines = Vec::new();
            for spec in routwatch::router::endpoints::PROBE {
                let (state, fields) = match client.raw(spec.path) {
                    Ok(body) => ("ok".to_string(), routwatch::scrub::field_names(&body)),
                    Err(e) => (e.class().to_string(), Vec::new()),
                };
                lines.push(routwatch::share::EndpointLine {
                    path: spec.path.to_string(),
                    state,
                    fields,
                });
            }
            let snap = headless::collect(&mut client, &cfg.router.ip)?;
            client.logout();

            let when = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let text =
                routwatch::share::render(env!("CARGO_PKG_VERSION"), when, &report, &snap, &lines);
            let path = out
                .unwrap_or_else(|| std::path::PathBuf::from(format!("routwatch-share-{when}.md")));
            routwatch::share::write(&text, &path)
                .map_err(|e| ApiError::Config(format!("{}: {e}", path.display())))?;
            println!("share written: {} ({} bytes)", path.display(), text.len());
            println!("paste it in a model report; it carries no serial, IMEI, MAC or SSID");
            Ok(())
        }
        Some(Cmd::Dump { out, json, force }) => {
            let mut client = connect(&cfg, cli.password_stdin)?;
            if json {
                let path = out.unwrap_or_else(|| std::path::PathBuf::from("routwatch-dump.json"));
                let bytes =
                    headless::dump_to(&mut client, &cfg.router.ip, &path, cli.redact, force)?;
                client.logout();
                println!("dump written: {} ({bytes} bytes)", path.display());
                return Ok(());
            }
            let mut text = String::new();
            for spec in routwatch::router::endpoints::PROBE {
                text.push_str(&format!("\n##### {} #####\n", spec.path));
                match client.raw(spec.path) {
                    Ok(body) => {
                        let body = if cli.redact {
                            routwatch::scrub::scrub_xml(body.trim())
                        } else {
                            body.trim().to_string()
                        };
                        text.push_str(&body);
                    }
                    Err(e) => text.push_str(&format!("<error: {e}>")),
                }
                text.push('\n');
            }
            client.logout();
            match out {
                Some(path) => {
                    routwatch::output::write_private(&path, text.as_bytes(), force)
                        .map_err(|e| ApiError::Config(format!("{}: {e}", path.display())))?;
                    println!("wrote {}", path.display());
                }
                None => print!("{text}"),
            }
            Ok(())
        }
        Some(Cmd::Preview {
            ref size,
            ref fixture,
            ref history_fixture,
            ref extras_fixture,
            ref usage_fixture,
            demo_confirm,
            demo_settings,
            demo_open,
            demo_history,
            ref align_fixture,
            align_rows,
            ansi,
        }) => {
            let (w, h) = parse_size(size)?;
            // A sweep frame needs a snapshot to render at all, and a hidden
            // review flag must never reach a router: refuse before the connect
            // below can dial one.
            if align_fixture.is_some() && fixture.is_none() {
                return Err(ApiError::Config(
                    "--align-fixture needs --fixture: the tab renders against a snapshot"
                        .to_string(),
                ));
            }
            if align_fixture.is_none() && align_rows.is_some() {
                return Err(ApiError::Config(
                    "--align-rows needs --align-fixture".to_string(),
                ));
            }
            let mut app = build_app(&cli, &cfg)?;
            app.usage = preview_usage(fixture.as_deref(), usage_fixture.as_deref())?;
            let mut snap: Snapshot = match fixture {
                Some(path) => {
                    let raw = std::fs::read_to_string(path)
                        .map_err(|e| ApiError::Config(format!("{}: {e}", path.display())))?;
                    serde_json::from_str(&raw)
                        .map_err(|e| ApiError::Config(format!("{}: {e}", path.display())))?
                }
                None => {
                    let mut client = connect(&cfg, cli.password_stdin)?;
                    let s = headless::collect(&mut client, &cfg.router.ip)?;
                    client.logout();
                    s
                }
            };
            if cli.redact {
                let masked = routwatch::report::redacted(&snap);
                // The ledger names its router by address; a ledger kept for
                // this router follows the stand-in, or the masked address
                // would read as a router change and restart the baseline.
                if app.usage.router == snap.router {
                    app.usage.router = masked.router.clone();
                }
                snap = masked;
                app.hide_router = true;
            }
            app.net.preview = true;
            app.on_snapshot(snap, 0);
            // The fixture is one client read; a preview shows that one, not a history.
            app.note_clients_read();
            if let Some(p) = extras_fixture {
                let raw = std::fs::read_to_string(p)
                    .map_err(|e| ApiError::Config(format!("{}: {e}", p.display())))?;
                let extras: routwatch::model::DeviceExtras = serde_json::from_str(&raw)
                    .map_err(|e| ApiError::Config(format!("{}: {e}", p.display())))?;
                let extras = if cli.redact {
                    routwatch::report::redacted_extras(&extras)
                } else {
                    extras
                };
                app.on_extras(extras);
                app.mark_extras_requested();
            }
            if let Some(p) = history_fixture {
                let text = std::fs::read_to_string(p)
                    .map_err(|e| ApiError::Config(format!("{}: {e}", p.display())))?;
                let loaded = routwatch::history::load_from_str(&text);
                app.history = loaded
                    .rows
                    .into_iter()
                    .take(routwatch::history::SHOWN)
                    .collect();
                app.history_total = loaded.total;
            }
            if demo_confirm {
                app.begin_confirm();
            }
            if demo_settings {
                app.settings_open = true;
            }
            if demo_open {
                app.sms_open();
            }
            app.demo_history(demo_history);
            if let Some(p) = align_fixture {
                let text = std::fs::read_to_string(p)
                    .map_err(|e| ApiError::Config(format!("{}: {e}", p.display())))?;
                let mut rows = routwatch::align::sweep_from_csv(&text).map_err(ApiError::Config)?;
                if let Some(n) = align_rows {
                    if n == 0 || n > rows.len() {
                        return Err(ApiError::Config(format!(
                            "--align-rows {n} is outside 1..={}",
                            rows.len()
                        )));
                    }
                    rows.truncate(n);
                }
                // Last, so the read the preview pushed and the demo ring both
                // give way to the file: the sample on screen is the sweep's.
                app.set_align_samples(rows);
            }
            if ansi {
                print!("{}", ui::render_ansi(&app, w, h));
            } else {
                print!("{}", ui::render_to_string(&app, w, h));
            }
            Ok(())
        }
    }
}

/// UI-only options, captured so commands can build an App after `cli.cmd` moves.
struct UiOpts {
    theme: Option<String>,
    view: Option<String>,
    graph: Option<String>,
    tab: Option<String>,
    config_path: Option<PathBuf>,
}

impl UiOpts {
    fn build(&self, cfg: &config::Config) -> Result<App, ApiError> {
        let theme = self.theme.clone().unwrap_or_else(|| cfg.app.theme.clone());
        let view = self
            .view
            .as_deref()
            .and_then(View::parse)
            .or_else(|| View::parse(&cfg.app.view))
            .unwrap_or(View::Full);
        let (graph, notice) = graph_choice(self.graph.as_deref(), &cfg.app.graph_style)?;
        let mut app = App::new(
            Theme::get(&theme),
            graph,
            view,
            cfg.app.budget_gb,
            cfg.app.refresh_ms,
        );
        if let Some(tab) = self.tab.as_deref().and_then(Tab::parse) {
            app.tab = tab;
        }
        if let Some(presets) = &cfg.app.presets {
            app.band_presets = presets.clone();
        }
        app.report_identity = cfg.app.report_identity;
        app.net.opt_in = cfg.app.kitty_latency;
        app.net.glyphs = net_glyphs(self.config_path.clone())?;
        app.bars.opt_in = cfg.app.kitty_bars;
        app.config_path = self.config_path.clone();
        report_graph(&mut app, notice);
        Ok(app)
    }
}

/// The Network line glyphs `[app] network_glyphs` asks for. Every screen that
/// builds an `App` (the live TUI, `preview` and `replay`) reads it here, so one
/// config draws the same lines everywhere and an unknown value is refused by
/// all of them.
fn net_glyphs(config_path: Option<PathBuf>) -> Result<routwatch::ui::plot::Glyphs, ApiError> {
    Ok(match config::load_network_glyphs(config_path)? {
        routwatch::config::NetworkGlyphs::Portable => routwatch::ui::plot::Glyphs::Portable,
        routwatch::config::NetworkGlyphs::Enhanced => routwatch::ui::plot::Glyphs::Enhanced,
    })
}

/// The one place a `--graph` value and the `graph_style` setting become a
/// renderer. Both go through `GraphStyle::resolve`, so a file written by an
/// older build keeps loading and an unknown name is one clear error.
fn graph_choice(
    flag: Option<&str>,
    setting: &str,
) -> Result<(GraphStyle, Option<String>), ApiError> {
    let choice = match flag {
        Some(v) => GraphStyle::resolve(v),
        None => GraphStyle::resolve(setting),
    }
    .map_err(ApiError::Usage)?;
    Ok((choice.style, choice.notice))
}

/// The ledger a preview renders. A live preview reads the real ledger, without
/// the lock and without writing, so its usage table matches the TUI. A fixture
/// preview never opens it: the frame is meant to be shared, and the real month
/// totals of the machine running it are not the fixture's. `--usage-fixture`
/// supplies a ledger for that frame and is read strictly.
fn preview_usage(
    fixture: Option<&std::path::Path>,
    usage_fixture: Option<&std::path::Path>,
) -> Result<routwatch::usage::Usage, ApiError> {
    match (fixture, usage_fixture) {
        (None, None) => Ok(routwatch::usage::load(&routwatch::usage::path())),
        (Some(_), None) => Ok(routwatch::usage::Usage::default()),
        (Some(_), Some(p)) => routwatch::usage::load_fixture(p)
            .map_err(|e| ApiError::Config(format!("{}: {e}", p.display()))),
        (None, Some(_)) => Err(ApiError::Config(
            "--usage-fixture needs --fixture: a live preview reads the real ledger".to_string(),
        )),
    }
}

/// Say the one line a retired value earns: to stderr for a script, and in the
/// events log for the person watching. The status bar is for what the router
/// is doing now; a config value this build reads differently is not that, and
/// a line there pushes the key hints of the tab off the bar.
fn report_graph(app: &mut App, notice: Option<String>) {
    if let Some(line) = notice {
        eprintln!("routwatch: {line}");
        app.log(routwatch::app::LogLevel::Warn, line);
    }
}

fn build_app(cli: &Cli, cfg: &config::Config) -> Result<App, ApiError> {
    let theme = cli.theme.clone().unwrap_or_else(|| cfg.app.theme.clone());
    let view = match cli.view.as_deref() {
        Some(v) => View::parse(v).ok_or_else(|| {
            let names: Vec<&str> = View::ALL.iter().map(|view| view.name()).collect();
            ApiError::Usage(format!("unknown view {v:?}; use {}", names.join(", ")))
        })?,
        None => View::parse(&cfg.app.view).unwrap_or(View::Full),
    };
    let (graph, notice) = graph_choice(cli.graph.as_deref(), &cfg.app.graph_style)?;
    let mut app = App::new(
        Theme::get(&theme),
        graph,
        view,
        cfg.app.budget_gb,
        cfg.app.refresh_ms,
    );
    if let Some(name) = cli.tab.as_deref() {
        let tab = Tab::parse(name).ok_or_else(|| {
            ApiError::Usage(format!("unknown tab {name:?}; run --help for the list"))
        })?;
        app.tab = tab;
    }
    if let Some(presets) = &cfg.app.presets {
        app.band_presets = presets.clone();
    }
    app.report_identity = cli.report_identity || cfg.app.report_identity;
    // Every TUI write passes two gates on this flag: the key handler refuses
    // first, and the router thread refuses any write command it was not
    // allowed. A write that passes both still confirms and reads the router back.
    app.allow_write = cli.allow_write;
    // One clamp, read by both the confirmation modal and the run itself.
    app.set_speed_cfg(cfg.app.speedtest.clone());
    app.net.opt_in = cfg.app.kitty_latency;
    app.net.glyphs = net_glyphs(cli.config.clone())?;
    app.bars.opt_in = cfg.app.kitty_bars;
    app.config_path = cli.config.clone();
    report_graph(&mut app, notice);
    Ok(app)
}

fn parse_size(s: &str) -> Result<(u16, u16), ApiError> {
    // The frame is a buffer of cells, so a size is a memory budget: 512x256 is
    // already larger than any terminal, and `u16::MAX` squared must not ask the
    // renderer for a four-gigabyte allocation.
    const MAX_W: u16 = 512;
    const MAX_H: u16 = 256;
    let (w, h) = s
        .split_once(['x', 'X'])
        .ok_or_else(|| ApiError::Usage(format!("bad size {s:?}; expected WIDTHxHEIGHT")))?;
    let w: u16 = w
        .trim()
        .parse()
        .map_err(|_| ApiError::Usage(format!("bad width {:?} in {s:?}", w.trim())))?;
    let h: u16 = h
        .trim()
        .parse()
        .map_err(|_| ApiError::Usage(format!("bad height {:?} in {s:?}", h.trim())))?;
    if w < 24 || h < 6 {
        return Err(ApiError::Usage(format!(
            "{w}x{h} is below the 24x6 minimum the frame can draw"
        )));
    }
    if w > MAX_W || h > MAX_H {
        return Err(ApiError::Usage(format!(
            "{w}x{h} is above the {MAX_W}x{MAX_H} ceiling; a frame that size is not a terminal"
        )));
    }
    Ok((w, h))
}

/// `--password-stdin` is read here, once, so every caller (commands, doctor and
/// the TUI) can pass the same value down instead of only some of them reading it.
fn read_stdin_password(enabled: bool) -> Result<Option<String>, ApiError> {
    if !enabled {
        return Ok(None);
    }
    let mut buf = String::new();
    std::io::stdin()
        .read_to_string(&mut buf)
        .map_err(|e| ApiError::Config(format!("stdin: {e}")))?;
    Ok(Some(buf.trim_end_matches(['\n', '\r']).to_string()))
}

fn read_password(cfg: &config::Config, stdin_password: Option<&str>) -> Result<String, ApiError> {
    config::resolve_password(&cfg.router.password, stdin_password).map(|(password, _)| password)
}

/// BoxType the firmware accepts for each folder name. Inbox is the only value
/// measured on the device; outbox and draft are the firmware's own numbering
/// and stay unverified (docs/limits.md says so).
fn sms_box(folder: &str) -> Result<u8, ApiError> {
    match folder {
        "inbox" => Ok(1),
        "outbox" => Ok(2),
        "draft" => Ok(3),
        other => Err(ApiError::Config(format!(
            "unknown SMS folder {other:?}: use inbox, outbox or draft"
        ))),
    }
}

/// The router address a DNS measurement also asks, or why there is none.
/// Without a config file the loader still answers a default address, which
/// names no router the user has.
fn router_to_ask(configured: bool, ip: &str) -> Result<std::net::IpAddr, &'static str> {
    if !configured {
        return Err("no config file names a router");
    }
    ip.parse()
        .or_else(|_| ip.parse().map(|a: std::net::SocketAddr| a.ip()))
        .map_err(|_| "the configured router is not an address")
}

/// Run one DNS measurement: the output, and whether the server answered at all.
fn measure_dns_cmd(
    plan: &routwatch::network::dns::DnsPlanRun,
    gate: &routwatch::network::probe::ProbeSupervisor,
    json: bool,
    redact: bool,
) -> Result<(String, bool), ApiError> {
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let mut report =
        routwatch::network::dns::run_dns(plan, gate, &cancel).map_err(ApiError::Config)?;
    if redact {
        report = report.redacted();
    }
    let text = if json {
        serde_json::to_string_pretty(&report).unwrap()
    } else {
        report.text()
    };
    Ok((text, report.answered()))
}

fn sms_list_cmd(
    cfg: &config::Config,
    stdin_password: bool,
    folder: &str,
    page: u32,
    limit: Option<u32>,
    json: bool,
    redact: bool,
) -> Result<(), ApiError> {
    let box_type = sms_box(folder)?;
    let mut client = connect(cfg, stdin_password)?;
    let mut rows = Vec::new();

    let mut page = page.max(1);
    let first = page;
    loop {
        match client.sms_list_in(page, box_type) {
            Ok(node) => {
                let mut batch = parse::parse_sms_list(&node);
                if batch.is_empty() {
                    break;
                }
                rows.append(&mut batch);
                if let Some(cap) = limit {
                    if rows.len() as u32 >= cap {
                        break;
                    }
                }
                page += 1;
                if page - first >= 24 {
                    break;
                }
            }
            Err(e) => {
                client.logout();
                return Err(ApiError::WriteFailed(format!(
                    "{folder} page {page}: {e} ({})",
                    e.class()
                )));
            }
        }
    }
    if let Some(cap) = limit {
        rows.truncate(cap as usize);
    }
    client.logout();
    print!("{}", sms_list_text(folder, first, &rows, json, redact));
    Ok(())
}

/// What `sms list` prints. Under `--redact` the sender and the body are
/// masked by `report::redacted_sms`, the same mask the preview uses.
fn sms_list_text(
    folder: &str,
    first: u32,
    rows: &[routwatch::model::SmsMessage],
    json: bool,
    redact: bool,
) -> String {
    use std::fmt::Write as _;
    let masked;
    let rows = if redact {
        masked = routwatch::report::redacted_sms(rows);
        &masked[..]
    } else {
        rows
    };
    if json {
        return format!(
            "{}\n",
            serde_json::to_string_pretty(&serde_json::json!({
                "folder": folder,
                "page": first,
                "messages": rows,
            }))
            .unwrap()
        );
    }
    let mut out = format!("{folder} page {first}: {} messages\n", rows.len());
    for m in rows {
        // The text is printed whole: clipping belongs to the TUI, never to a
        // command whose output someone may pipe into a file.
        let _ = writeln!(
            out,
            "{}  {}  {}  {}{}",
            m.index.as_deref().unwrap_or("-"),
            m.phone.as_deref().unwrap_or("-"),
            m.date.as_deref().unwrap_or("-"),
            if m.unread { "unread  " } else { "" },
            m.content.as_deref().unwrap_or("")
        );
    }
    out
}

fn sms_read_cmd(
    cfg: &config::Config,
    stdin_password: bool,
    index: &str,
    json: bool,
    redact: bool,
) -> Result<(), ApiError> {
    let mut client = connect(cfg, stdin_password)?;
    let mut found = None;
    for page in 1..=25u32 {
        match client.sms_list(page) {
            Ok(node) => {
                let rows = parse::parse_sms_list(&node);
                if rows.is_empty() {
                    break;
                }
                found = rows.into_iter().find(|m| m.index.as_deref() == Some(index));
                if found.is_some() {
                    break;
                }
            }
            Err(e) => {
                client.logout();
                return Err(ApiError::WriteFailed(format!("inbox page {page}: {e}")));
            }
        }
    }
    client.logout();
    let Some(m) = found else {
        // A missing index is a failure the caller can act on, never an empty
        // success that looks like an empty message.
        eprintln!("routwatch: no message with index {index} in the inbox");
        return Err(ApiError::Quiet(1));
    };
    print!("{}", sms_read_text(&m, json, redact));
    Ok(())
}

/// What `sms read` prints, masked under `--redact` like `sms list`.
fn sms_read_text(m: &routwatch::model::SmsMessage, json: bool, redact: bool) -> String {
    let masked;
    let m = if redact {
        masked = routwatch::report::redacted_sms(std::slice::from_ref(m));
        &masked[0]
    } else {
        m
    };
    if json {
        format!(
            "{}\n",
            serde_json::to_string_pretty(&serde_json::json!({
                "index": m.index,
                "phone": m.phone,
                "date": m.date,
                "unread": m.unread,
                "content": m.content,
            }))
            .unwrap()
        )
    } else {
        // Nothing is wrapped, shortened or re-ordered here: the terminal owns
        // direction and width, so the reader copies what the device stored.
        format!("{}\n", m.content.as_deref().unwrap_or(""))
    }
}

/// What a delete will remove, printed before it removes anything, whether or not
/// `--yes` is passed: a bulk delete that hides its own list is a wipe.
fn sms_plan(targets: &[String]) {
    println!("plan: delete {} messages", targets.len());
    for i in targets {
        println!("  index {i}");
    }
}

fn sms_delete_cmd(
    cfg: &config::Config,
    stdin_password: bool,
    indexes: &[String],
    all: bool,
    allow_write: bool,
    yes: bool,
    dry_run: bool,
) -> Result<(), ApiError> {
    // An empty argument list is not `--all`: the two spellings differ by the
    // whole inbox, so the shorter one is refused before the device is touched.
    if indexes.is_empty() && !all {
        eprintln!("sms delete needs at least one index, or --all to delete the whole inbox");
        return Err(ApiError::Quiet(3));
    }
    if !dry_run && !allow_write {
        eprintln!(
            "sms delete writes to the router: pass --allow-write, or --dry-run to see the plan"
        );
        return Err(ApiError::Quiet(3));
    }
    let mut targets: Vec<String> = indexes.to_vec();
    if !all {
        // The list came from the command line, so the plan needs no device.
        sms_plan(&targets);
        if dry_run {
            return Ok(());
        }
    }
    let mut client = connect(cfg, stdin_password)?;
    if all {
        // The plan is read from the device, not assumed: every index the inbox
        // answers with, page after page.
        targets.clear();
        for page in 1..=25u32 {
            match client.sms_list(page) {
                Ok(node) => {
                    let rows = parse::parse_sms_list(&node);
                    if rows.is_empty() {
                        break;
                    }
                    for m in rows {
                        if let Some(i) = m.index {
                            targets.push(i);
                        }
                    }
                }
                Err(e) => {
                    client.logout();
                    return Err(ApiError::WriteFailed(format!("inbox page {page}: {e}")));
                }
            }
        }
        if targets.is_empty() {
            client.logout();
            println!("nothing to delete: the inbox is empty");
            return Ok(());
        }
        sms_plan(&targets);
    }
    if dry_run || !yes {
        client.logout();
        if !dry_run {
            eprintln!("nothing was sent: pass --yes to confirm the delete");
            return Err(ApiError::Quiet(3));
        }
        return Ok(());
    }

    let cell = std::cell::RefCell::new(&mut client);
    let limits = routwatch::write::VerifyLimits::from_secs(cfg.app.verify_secs);
    let sleep = |d: std::time::Duration| std::thread::sleep(d);
    let reread = || -> Result<Vec<String>, ApiError> {
        let mut seen = Vec::new();
        for page in 1..=25u32 {
            let node = std::cell::RefCell::borrow_mut(&cell).sms_list(page)?;
            let rows = parse::parse_sms_list(&node);
            if rows.is_empty() {
                break;
            }
            for m in &rows {
                if let Some(i) = &m.index {
                    seen.push(i.clone());
                }
            }
        }
        Ok(seen)
    };
    let report = routwatch::write::run_delete(
        &targets,
        |i| {
            std::cell::RefCell::borrow_mut(&cell)
                .sms_delete(i)
                .map(|_| ())
        },
        reread,
        limits,
        sleep,
    );
    std::cell::RefCell::borrow_mut(&cell).logout();
    println!("{}", report.summary());
    for line in report.details() {
        println!("  {line}");
    }
    if !report.settled() {
        // A delete that was not read back is a failure, whatever the POST said.
        return Err(ApiError::Quiet(1));
    }
    Ok(())
}

/// Band advice from the logs. Reads only: the one request it makes is the
/// advertised list, and a router that does not answer narrows the advice
/// instead of stopping it.
fn bands_advise(
    cfg: &config::Config,
    password_stdin: bool,
    json: bool,
    window: Option<u64>,
    min_rows: Option<usize>,
    scans_path: Option<PathBuf>,
) -> Result<(), ApiError> {
    let source = routwatch::incidents::Source::load();
    let window_secs = window.unwrap_or(routwatch::advisor::WINDOW_SECS);
    let now = routwatch::record::now_unix();
    // The same window rule as compare: rank the gaps inside the advice window,
    // and say nothing when there are fewer than two reads to rank.
    let smear = routwatch::incidents::smear_in_window(
        &source.signal.iter().map(|r| r.at_unix).collect::<Vec<_>>(),
        now.saturating_sub(window_secs),
        now,
    );

    let scans = match scans_path.as_deref() {
        Some(path) => {
            let raw = std::fs::read_to_string(path)
                .map_err(|e| ApiError::Config(format!("{}: {e}", path.display())))?;
            serde_json::from_str::<Vec<routwatch::scan::SetResult>>(&raw).map_err(|e| {
                ApiError::Config(format!(
                    "{}: not the output of `scan --json` ({e})",
                    path.display()
                ))
            })?
        }
        None => Vec::new(),
    };

    let mut extra: Vec<String> = Vec::new();
    let advertised = match connect(cfg, password_stdin) {
        Ok(mut client) => {
            let list = match client.get("net/net-mode-list") {
                Ok(node) => routwatch::router::bands::from_net_mode_list(&node)
                    .defs
                    .iter()
                    .filter_map(|d| d.band)
                    .collect::<Vec<u8>>(),
                Err(e) => {
                    extra.push(format!("the router did not answer net/net-mode-list: {e}"));
                    Vec::new()
                }
            };
            client.logout();
            list
        }
        Err(e) => {
            extra.push(format!("the router was not read: {e}"));
            Vec::new()
        }
    };
    if advertised.is_empty() {
        extra.push(
            "the advertised band list is unknown: a set is not checked against the firmware".into(),
        );
    }
    if scans.is_empty() {
        extra.push("no scan results were given: set advice needs `scan --json` output".into());
    }

    let presets: Vec<(String, Vec<u8>)> = cfg
        .app
        .presets
        .clone()
        .unwrap_or_else(config::default_presets)
        .into_iter()
        .map(|p| (p.name, p.bands))
        .collect();

    let advice = routwatch::advisor::advise(&routwatch::advisor::Input {
        signal: &source.signal,
        speed: &source.speed,
        scans: &scans,
        advertised: &advertised,
        presets: &presets,
        now_unix: routwatch::record::now_unix(),
        window_secs,
        min_rows: min_rows.unwrap_or(routwatch::advisor::MIN_ROWS),
        smear_ms: smear,
    });

    if json {
        let mut out = advice.clone();
        out.notes.extend(extra);
        println!("{}", serde_json::to_string_pretty(&out).unwrap());
        return Ok(());
    }

    let mhz = |band: &str| -> String { band.to_string() };
    match advice.smear_ms {
        Some(ms) => println!(
            "window: last {} s, {} rows used, smear {} ms",
            advice.window_secs, advice.rows_used, ms
        ),
        None => println!(
            "window: last {} s, {} rows used, smear not measurable: fewer than two reads inside \
             the window",
            advice.window_secs, advice.rows_used
        ),
    }
    println!(
        "confidence: {} (served {}, sets {})",
        advice.confidence.as_str(),
        advice.served_confidence.as_str(),
        advice.set_confidence.as_str()
    );
    if advice.dropped_in_smear > 0 {
        println!(
            "dropped: {} read(s) inside a band change stay unattributed",
            advice.dropped_in_smear
        );
    }
    println!();
    println!("served bands: the log records what was served, not the set configured");
    if advice.served.is_empty() {
        println!("  none in the window");
    }
    for row in &advice.served {
        let mbps = row
            .download_median_mbps
            .map(|m| format!("{m:.1} Mbps"))
            .unwrap_or_else(|| "-".into());
        println!(
            "  {:<6} {:>5} rows {:>4.0}%  rsrp {}  sinr {}  {} ({} measured)",
            mhz(&row.band),
            row.rows,
            row.share * 100.0,
            row.rsrp_median
                .map(|v| format!("{v:.0}"))
                .unwrap_or_else(|| "-".into()),
            row.sinr_median
                .map(|v| format!("{v:.1}"))
                .unwrap_or_else(|| "-".into()),
            mbps,
            row.measurements
        );
    }
    println!();
    println!("sets: only from scan results");
    if advice.sets.is_empty() {
        println!("  none measured");
    }
    for set in &advice.sets {
        let names: Vec<String> = set.bands.iter().map(|b| format!("B{b}")).collect();
        println!(
            "  {:<20} {:>3} measured  median {}",
            names.join("+"),
            set.measurements,
            set.download_median_mbps
                .map(|m| format!("{m:.1} Mbps"))
                .unwrap_or_else(|| "-".into())
        );
    }
    println!();
    println!("notes:");
    for note in advice.notes.iter().chain(extra.iter()) {
        println!("  - {note}");
    }
    if advice.missing.is_empty() {
        println!("missing: nothing");
    } else {
        println!("missing:");
        for item in &advice.missing {
            println!("  - {item}");
        }
    }
    Ok(())
}

fn connect(cfg: &config::Config, password_stdin: bool) -> Result<HuaweiClient, ApiError> {
    Ok(connect_with(cfg, password_stdin)?.0)
}

/// How long `privacy --diff` waits between its two reads. The firmware answers
/// some documents in about 45 ms and others in about 1500 ms depending on which
/// tail it is in, so a second read with no pause could be the same fluke as the
/// first. Two seconds is cheap next to a false alarm about a security setting.
const SETTLE_SECS: u64 = 2;

/// The shortest interval `privacy --watch` accepts. A privacy answer is not a
/// signal metric: reading it more often costs the router and buys nothing.
const MIN_WATCH_SECS: u64 = 10;

/// One event row when a snapshot found field names that moved. Names only: a
/// value here would put a setting into a file the diff deliberately keeps clean,
/// and a fingerprint would be one more thing to steal without saying what moved.
fn log_config_change(before: &config_snapshot::Snapshot, now: &config_snapshot::Snapshot) {
    let Some(path) = routwatch::events::path() else {
        return;
    };
    let report = config_snapshot::diff(before, now);
    let (outcome, detail) = if report.firmware_changed {
        ("firmware-changed", None)
    } else if report.rows.is_empty() {
        return;
    } else {
        let mut names: Vec<String> = report
            .rows
            .iter()
            .map(|r| {
                r.key
                    .split(" (presence only)")
                    .next()
                    .unwrap_or(&r.key)
                    .to_string()
            })
            .collect();
        names.truncate(12);
        ("changed", Some(names.join(", ")))
    };
    let row = routwatch::events::ObsEvent::new(
        routwatch::events::EventKind::Config,
        "device",
        now.at_unix,
        outcome,
        detail,
    );
    let _ = routwatch::events::append(&path, &row);
}

/// The incident list as the logs stand right now. Derived, never stored.
fn incidents_now() -> Vec<routwatch::incidents::Incident> {
    routwatch::incidents::detect(&routwatch::incidents::Source::load())
}

fn confidence_word(c: routwatch::incidents::Confidence) -> &'static str {
    match c {
        routwatch::incidents::Confidence::Low => "low",
        routwatch::incidents::Confidence::Medium => "med",
        routwatch::incidents::Confidence::High => "high",
    }
}

fn privacy_baseline_path() -> Result<std::path::PathBuf, ApiError> {
    routwatch::privacy_drift::path()
        .ok_or_else(|| ApiError::Config("no data directory for the privacy baseline".to_string()))
}

/// `privacy --save` records the baseline; `privacy --diff` reads twice and
/// reports what moved. Both exit non-zero on a failure the caller can act on:
/// a saved baseline cannot be written, a baseline is missing, or a drift settled.
fn privacy_baseline(
    cfg: &config::Config,
    stdin_password: bool,
    json: bool,
    save: bool,
) -> Result<(), ApiError> {
    let path = privacy_baseline_path()?;
    let mut client = connect(cfg, stdin_password)?;
    let first = routwatch::privacy::Audit::collect(&mut client);
    if save {
        let base = routwatch::privacy_drift::Baseline::from_audit(&first, record::now_unix());
        routwatch::privacy_drift::save(&path, &base)
            .map_err(|e| ApiError::Config(format!("{}: {e}", path.display())))?;
        client.logout();
        if json {
            println!("{}", serde_json::to_string_pretty(&base).unwrap());
        } else {
            println!(
                "baseline saved: {} ({} checks, mode 0600)",
                path.display(),
                base.checks.len()
            );
        }
        return Ok(());
    }
    let base = match routwatch::privacy_drift::load(&path).map_err(ApiError::Config)? {
        Some(b) => b,
        None => {
            client.logout();
            return Err(ApiError::Usage(format!(
                "no baseline at {}: run `routwatch privacy --save` first",
                path.display()
            )));
        }
    };
    std::thread::sleep(Duration::from_secs(SETTLE_SECS));
    let second = routwatch::privacy::Audit::collect(&mut client);
    client.logout();
    // One filter for both reads: the first arms a candidate, the second settles
    // it. Neither read alone can report anything.
    let mut agree = routwatch::privacy_drift::Agree::default();
    let _ = agree.observe(&base, &first);
    let drifts = agree.observe(&base, &second);
    if json {
        let rows: Vec<_> = drifts
            .iter()
            .map(|d| serde_json::json!({"name": d.name, "from": d.from, "to": d.to}))
            .collect();
        let out = serde_json::json!({
            "baseline": path.display().to_string(),
            "saved_at": base.saved_at,
            "checks": base.checks.len(),
            "drift": rows,
        });
        println!("{}", serde_json::to_string_pretty(&out).unwrap());
    } else if drifts.is_empty() {
        println!(
            "no drift: {} checks still answer what the baseline recorded",
            base.checks.len()
        );
    } else {
        for d in &drifts {
            println!("{}", d.line());
        }
        println!(
            "{} drift(s) against the baseline saved at {} (unix)",
            drifts.len(),
            base.saved_at
        );
    }
    if drifts.is_empty() {
        Ok(())
    } else {
        Err(ApiError::Quiet(1))
    }
}

/// Watch the same checks on one session. The connection is not re-established
/// here: a lost session shows up as `unknown` rows, which are not drift, so a
/// watch left alone cannot invent a change. Restart it after a router reboot.
fn privacy_watch(cfg: &config::Config, stdin_password: bool, secs: u64) -> Result<(), ApiError> {
    let path = privacy_baseline_path()?;
    let base = match routwatch::privacy_drift::load(&path).map_err(ApiError::Config)? {
        Some(b) => b,
        None => {
            return Err(ApiError::Usage(format!(
                "no baseline at {}: run `routwatch privacy --save` first",
                path.display()
            )))
        }
    };
    let every = Duration::from_secs(secs.max(MIN_WATCH_SECS));
    let mut client = connect(cfg, stdin_password)?;
    let mut agree = routwatch::privacy_drift::Agree::default();
    let started = Instant::now();
    println!(
        "watching {} checks every {}s against {} (Ctrl-C to stop)",
        base.checks.len(),
        every.as_secs(),
        path.display()
    );
    loop {
        let audit = routwatch::privacy::Audit::collect(&mut client);
        for d in agree.observe(&base, &audit) {
            println!("[+{}s] {}", started.elapsed().as_secs(), d.line());
        }
        std::thread::sleep(every);
    }
}

/// The same login, keeping the credentials: a command that holds the session
/// open across a radio restart must be able to sign in again on its own.
fn connect_with(
    cfg: &config::Config,
    password_stdin: bool,
) -> Result<(HuaweiClient, (String, String)), ApiError> {
    let stdin_password = read_stdin_password(password_stdin)?;
    let password = read_password(cfg, stdin_password.as_deref())?;
    let mut client = HuaweiClient::new(&cfg.router.ip, cfg.app.timeout_ms);
    client.login(&cfg.router.username, &password)?;
    Ok((client, (cfg.router.username.clone(), password)))
}

/// One line from stdin, `y` in either case. Anything else, or no stdin at all,
/// means no: the revert is offered, never taken.
fn confirmed_on_stdin() -> bool {
    let mut line = String::new();
    match std::io::stdin().read_line(&mut line) {
        Ok(_) => matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes"),
        Err(_) => false,
    }
}

/// The watch, wired to this process: a real clock, real stdin, stdout lines.
fn watch_link(
    client: &mut HuaweiClient,
    creds: &(String, String),
    undo: Option<(&bands::BandPayload, &WriteIntent)>,
    verify_secs: u64,
    secs: u64,
) -> Result<(), ApiError> {
    let mut sleep = |d: Duration| std::thread::sleep(d);
    let mut confirm = confirmed_on_stdin;
    let mut log = |line: String| println!("watch: {line}");
    let mut io = routwatch::watch::WatchIo {
        sleep: &mut sleep,
        confirm: &mut confirm,
        log: &mut log,
    };
    routwatch::watch::watch_link(
        client,
        (creds.0.as_str(), creds.1.as_str()),
        undo,
        verify_secs,
        secs,
        &mut io,
    )?;
    Ok(())
}

// --------------------------------------------------------------------- TUI

/// Runs the restore closure exactly once, on drop. Every early return between
/// raw mode and the event loop must restore echo, canonical input and signals,
/// `?` included.
struct RestoreOnDrop<F: FnMut()>(Option<F>);

impl<F: FnMut()> Drop for RestoreOnDrop<F> {
    fn drop(&mut self) {
        if let Some(mut f) = self.0.take() {
            f();
        }
    }
}

fn restore_terminal() {
    let _ = disable_raw_mode();
    let _ = execute!(std::io::stdout(), LeaveAlternateScreen);
}

/// A panic inside the TUI would otherwise unwind past the guard's usefulness
/// on some paths and print the message into the alternate screen; restoring in
/// the hook means the backtrace lands on a normal terminal.
fn install_restore_hook() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let default = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            restore_terminal();
            default(info);
        }));
    });
}

/// Set by the stop handler and read on every pass of a screen loop: a signal
/// never runs a destructor, so the loop leaves through the path that puts the
/// tty back, on SIGHUP from a closed window and SIGTERM from a logout.
static TERMINATED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The cooked terminal settings, captured before raw mode and owned for the
/// life of the process, so the escape hatch below can put the tty back with a
/// call that is safe inside a signal handler.
static ORIG_TERMIOS: std::sync::atomic::AtomicPtr<libc::termios> =
    std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());

extern "C" fn on_terminate(_sig: libc::c_int) {
    // The first delivery asks the loop to leave. A second one says the loop
    // did not, which is the only state the user can still act on without
    // SIGKILL, so it is an escape hatch: restore the tty and go. Only
    // `tcsetattr`, `write` and `_exit` may run here, so the screen is left
    // through a direct write rather than through the terminal library.
    if TERMINATED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        const RESET: &[u8] = b"\x1b[?1049l\x1b[?25h\x1b[0m";
        let saved = ORIG_TERMIOS.load(std::sync::atomic::Ordering::SeqCst);
        unsafe {
            if !saved.is_null() {
                libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, saved);
            }
            libc::write(libc::STDOUT_FILENO, RESET.as_ptr().cast(), RESET.len());
            libc::_exit(130);
        }
    }
}

/// Installed before raw mode is entered, so the two signals that end a session
/// from outside are handled for the whole time the screen owns the tty.
fn install_stop_handler() {
    // Captured while the terminal is still cooked: this is what the escape
    // hatch restores, and it is leaked on purpose because a signal handler may
    // read it at any point until the process ends.
    if ORIG_TERMIOS
        .load(std::sync::atomic::Ordering::SeqCst)
        .is_null()
    {
        let mut saved = std::mem::MaybeUninit::<libc::termios>::uninit();
        if unsafe { libc::tcgetattr(libc::STDIN_FILENO, saved.as_mut_ptr()) } == 0 {
            let leaked: *mut libc::termios = Box::leak(Box::new(unsafe { saved.assume_init() }));
            ORIG_TERMIOS.store(leaked, std::sync::atomic::Ordering::SeqCst);
        }
    }
    let handler: extern "C" fn(libc::c_int) = on_terminate;
    unsafe {
        libc::signal(libc::SIGTERM, handler as libc::sighandler_t);
        libc::signal(libc::SIGHUP, handler as libc::sighandler_t);
    }
}

/// Set by the hangup watchdog. The descriptor it puts in place of a dead
/// terminal is quiet, and quiet alone would read as "no key yet" for ever.
static HUNG_UP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The far end of that descriptor. Dropping it would hang up the new input too.
static QUIET_PEER: std::sync::OnceLock<std::os::unix::net::UnixStream> = std::sync::OnceLock::new();

/// Ends a session whose terminal hangs up while the loop is inside the event
/// library's poll. crossterm 0.29 (measured 2026-12-25) reads there until it has
/// an event or `WouldBlock`, and a hung-up terminal answers every read with end
/// of file, so that call never returns and no flag of ours is read again.
///
/// The thread waits for the hangup and gives the library a descriptor that
/// answers `WouldBlock`. The loop then leaves by its ordinary exit, with the
/// logout and the ledger that belong to it. `TERMINATED` stays with the stop
/// handler, which takes a second setting for a loop that does not answer and
/// ends the process on the spot.
fn install_hangup_watchdog() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        std::thread::spawn(|| {
            // The wait is finite, so it is asked again.
            while wait_for_hangup(Duration::MAX) != InputWait::Gone {}
            // Before the swap, or a loop could find a quiet terminal in between.
            HUNG_UP.store(true, std::sync::atomic::Ordering::SeqCst);
            unwedge_input();
        });
    });
}

/// Puts an open, empty, non-blocking socket on the screen's input. The other
/// descriptors of the terminal stay as they are. A session whose stdin is not
/// the terminal is not covered: the library then reads a descriptor of its own.
fn unwedge_input() {
    let Ok((quiet, peer)) = std::os::unix::net::UnixStream::pair() else {
        return;
    };
    if quiet.set_nonblocking(true).is_err() {
        return;
    }
    if QUIET_PEER.set(peer).is_err() {
        return;
    }
    // The library reads the number, so the swap is made on the number.
    unsafe {
        libc::dup2(std::os::fd::AsRawFd::as_raw_fd(&quiet), libc::STDIN_FILENO);
    }
}

fn run_tui(mut app: App, cfg: config::Config, password: String) -> Result<(), ApiError> {
    // The ledger lives beside the recordings, under the user's data dir. One
    // writer at a time: a second window runs read-only rather than racing.
    let usage_path = routwatch::usage::path();
    app.events_file = routwatch::events::path();
    let (tx, rx) = worker::spawn(cfg, password, app.allow_write);

    install_stop_handler();
    install_hangup_watchdog();
    install_restore_hook();
    enable_raw_mode().map_err(|e| ApiError::Config(format!("raw mode: {e}")))?;
    let _restore = RestoreOnDrop(Some(restore_terminal));
    let mut stdout = std::io::stdout();
    execute!(stdout, EnterAlternateScreen)
        .map_err(|e| ApiError::Config(format!("alt screen: {e}")))?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal =
        Terminal::new(backend).map_err(|e| ApiError::Config(format!("terminal: {e}")))?;
    // No clear here. The alternate screen is empty, and the first draw paints
    // every cell anyway. `Terminal::clear` also asks the terminal for its cursor
    // position, which on a bare PTY is never answered and costs crossterm's
    // 2 s read timeout before the first frame (measured 2026-11-22: raw
    // Clear(All) 0.0 ms, `Terminal::clear` 2000 ms, whole boot 0.9 ms without
    // it). A resize still clears, because there the buffers really are stale.

    // The first frame goes out before any startup read, so the screen answers at
    // once and the panels say they are collecting while the remaining work
    // (measured 2.8 ms on a full ledger) happens behind it.
    terminal.draw(|f| ui::draw(f, &app)).ok();
    app.mark_drawn();
    let mut painted = std::time::Instant::now();

    let mut layers = ui::kitty::Layers::new(app.net.opt_in || app.bars.opt_in);
    if let Ok(table) = std::fs::read_to_string("/proc/net/route") {
        if let Some((iface, ip)) = routwatch::network::probe::default_route(&table) {
            let _ = app.net.target(&ip.to_string());
            app.net.gateway = Some(ip);
            if !iface.contains('/') && !iface.starts_with('.') {
                app.net.interface = iface.to_string();
                app.net.mtu = std::fs::read_to_string(format!("/sys/class/net/{iface}/mtu"))
                    .ok()
                    .and_then(|x| x.trim().parse().ok());
            }
        }
    }
    if app.net.key().is_none() {
        let _ = app.net.target("127.0.0.1");
    }
    app.usage = routwatch::usage::load(&usage_path);
    match routwatch::usage::claim(&usage_path) {
        Ok(Some(guard)) => {
            app.usage_lock = Some(guard);
            app.usage_path = Some(usage_path);
        }
        Ok(None) => app.note("another routwatch is using the ledger: read-only this session"),
        Err(e) => app.note(format!("usage ledger not locked: {e}")),
    }
    // Read once at start; the panel stays current by appending what it records.
    app.load_history();
    // Incidents are a reading of the logs, so they are re-derived on a slow
    // timer rather than on every snapshot.
    app.load_incidents();
    // Seeds the Align ledger once; `on_snapshot` keeps it current from here.
    app.load_cells();
    let mut incidents_at = std::time::Instant::now();
    // The guard is a reading of the signal log too, and that log gains at most
    // one row a minute (SIGNAL_SAMPLE_SECS), so five minutes is enough to notice
    // a change and cheap enough to re-parse (4320 rows: 131 ms in a debug build).
    const GUARD_REFRESH_SECS: u64 = 300;
    app.load_guard();
    let mut guard_at = std::time::Instant::now();
    let mut host_at: Option<std::time::Instant> = None;
    let mut draw_failed: Option<ApiError> = None;
    app.mark_dirty();

    while !app.quit {
        if TERMINATED.load(std::sync::atomic::Ordering::SeqCst) {
            // Leaving through the same break a closed window takes: the usage
            // file is saved, the worker is told to log out, and the guard
            // restores the tty.
            break;
        }
        drain(&mut app, &rx);
        if app.net.drain() {
            app.mark_dirty()
        }
        if app.drain_dns() || (app.tab == Tab::Dns && app.dns.refresh_list()) {
            app.mark_dirty()
        }
        // Host tables are re-read while the Network tab is open, so a route
        // or interface change shows within the period instead of keeping the
        // startup read. procfs reads are in-memory and capped.
        if app.tab == Tab::Network
            && app.net.replay.is_none()
            && !app.net.preview
            && (std::mem::take(&mut app.net.topo.reread)
                || host_at
                    .is_none_or(|t: std::time::Instant| t.elapsed().as_secs() >= HOST_REFRESH_SECS))
        {
            app.net.set_host(routwatch::network::host::HostFacts::read(
                std::path::Path::new("/"),
                routwatch::network::unix_ms_now(),
            ));
            host_at = Some(std::time::Instant::now());
            app.mark_dirty()
        }
        if incidents_at.elapsed().as_secs() >= 60 {
            app.load_incidents();
            incidents_at = std::time::Instant::now();
        }
        if guard_at.elapsed().as_secs() >= GUARD_REFRESH_SECS {
            app.load_guard();
            guard_at = std::time::Instant::now();
        }
        // Once every 30 s, not on every poll: the ledger is a file, and the
        // counters move by kilobytes a second.
        if app.usage_dirty
            && app
                .usage_saved
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(30))
        {
            if let Some(path) = app.usage_path.as_deref() {
                let saved = routwatch::usage::save(path, &app.usage);
                match saved {
                    Ok(()) => {
                        app.usage_dirty = false;
                        app.usage_saved = Some(std::time::Instant::now());
                    }
                    Err(e) => app.note(format!("usage not saved: {e}")),
                }
            }
        }
        // A frame is drawn because something changed, or because the age text
        // has to tick. Drawing on every pass repainted identical cells at the
        // poll rate for no reason.
        if frame_due(&app, painted.elapsed()) {
            // A failed draw leaves through the same exit as a hangup, so the
            // ledger is saved and the worker logs out on the way.
            if let Err(e) = draw_session(&mut terminal, &app, &mut layers) {
                draw_failed = Some(e);
                break;
            }
            app.mark_drawn();
            painted = std::time::Instant::now();
        }

        // `poll(2)` on the terminal decides whether to ask the event library
        // anything at all. Measured on a closed pty with an initialised
        // reader, the library's own poll never returns, so a loop that asks it
        // first can never learn that its window is gone.
        let mut gone = false;
        let mut pass = drain_events(&mut app, &tx, || match wait_for_input(Duration::ZERO) {
            InputWait::Ready | InputWait::TimedOut => match poll_events(Duration::ZERO) {
                Ok(true) => Some(event::read()),
                Ok(false) => None,
                // A poll error on the input means the terminal is gone, not
                // that no key is waiting: swallowing it left the loop with no
                // way to learn its window had closed.
                Err(e) => Some(Err(e)),
            },
            InputWait::Gone => {
                gone = true;
                None
            }
            InputWait::Interrupted => None,
        });
        pass.closed |= gone;
        // A resize must repaint from scratch: the terminal has already
        // discarded the old cells, and anything the diff thinks it already drew
        // is now a hole. Clearing costs one full frame and is what keeps a plot
        // from looking cut after a zoom.
        if pass.resized {
            terminal.clear().ok();
            // The loop draws on change only, and a cleared terminal is a change
            // nothing else announces: without this the screen stays blank until
            // the next snapshot or the one second pulse.
            app.needs_draw = true;
        }
        if !pass.handled && !pass.closed {
            // Nothing was waiting: sleep here rather than spin. A key wakes
            // this at once, so the timeout only bounds how late the age text
            // notices its next second. A hangup during the sleep is the same
            // exit as a hangup during the drain, so it is reported as one.
            if wait_for_input(Duration::from_millis(200)) == InputWait::Gone {
                pass.closed = true;
            }
        }
        if pass.closed {
            break;
        }
    }

    app.net.cancel();
    app.net.cancel_trace();
    app.dns.stop();
    // A session that ends while recording closes its file the way `*` does.
    app.stop_recording();
    drop(layers);
    // Last write before the terminal goes back: whatever the 30 s window would
    // have kept is worth one more small file, and this is the only moment the
    // lock is known to still be ours.
    if app.usage_dirty {
        if let Some(path) = app.usage_path.as_deref() {
            let _ = routwatch::usage::save(path, &app.usage);
        }
    }

    // Wait for the worker to log out; the process must not exit before the
    // router sees the logout POST.
    let (ack_tx, ack_rx) = std::sync::mpsc::sync_channel(0);
    let _ = tx.send(WorkerCmd::Stop(ack_tx));
    let _ = ack_rx.recv_timeout(Duration::from_secs(3));
    release_terminal(terminal);
    drop(_restore);
    if let Some(e) = draw_failed.filter(|_| !screen_gone()) {
        return Err(e);
    }
    // Not `println!`, for the reason given at the end of `run_replay`.
    let _ = writeln!(
        std::io::stdout(),
        "routwatch: session closed (last sample {}s old)",
        app.age().map(|a| a.as_secs()).unwrap_or(0)
    );
    Ok(())
}

/// Frames for `replay --json --redact`. The appendix is redacted, never
/// dropped, so a pasted replay keeps its measurements.
fn redacted_frames(frames: Vec<record::RecordFrame>) -> Vec<record::RecordFrame> {
    let mut mask = routwatch::report::Redactor::new();
    let mut targets = routwatch::network::radio::TargetMask::default();
    frames
        .into_iter()
        .map(|f| {
            let mut out = record::RecordFrame::new(f.at, mask.snapshot(&f.snapshot));
            out.network = f.network.as_ref().map(|a| a.redacted_with(&mut targets));
            out
        })
        .collect()
}

/// Hands the screen back without the terminal library's drop. ratatui-core
/// 0.1.2 (measured 2026-12-25) shows the cursor from `Drop` and reports a
/// failure with `eprintln!`, which panics when stderr is the terminal that
/// hung up. A terminal whose cursor cannot be shown is left to the process
/// exit instead.
fn release_terminal(mut terminal: Terminal<CrosstermBackend<std::io::Stdout>>) {
    if terminal.show_cursor().is_err() {
        std::mem::forget(terminal);
    }
}

/// Whether the descriptor the screen writes to has hung up or closed. A draw
/// that failed on a screen still there is the session's own error and is
/// reported; one that failed on a gone screen is a hangup.
fn screen_gone() -> bool {
    poll_fd(libc::STDOUT_FILENO, 0, Duration::ZERO) == InputWait::Gone
}

fn draw_session(
    terminal: &mut Terminal<CrosstermBackend<std::io::Stdout>>,
    app: &App,
    layers: &mut ui::kitty::Layers,
) -> Result<(), ApiError> {
    hold_pre_draw_window();
    layers.prepare(app);
    terminal
        .draw(|f| {
            ui::draw(f, app);
            layers.capture(app, f.buffer_mut());
        })
        .map_err(|e| ApiError::Config(format!("terminal: {e}")))?;
    if !layers.finish(app) {
        terminal
            .draw(|f| ui::draw(f, app))
            .map_err(|e| ApiError::Config(format!("terminal: {e}")))?;
    }
    Ok(())
}

/// The keys only the DNS tab has, and the preset keys while the list is folded.
fn dns_key(app: &mut App, code: KeyCode) -> bool {
    if app.tab != Tab::Dns {
        return false;
    }
    let preset = matches!(
        code,
        KeyCode::Down | KeyCode::Up | KeyCode::Enter | KeyCode::Char('j' | 'k' | 'a')
    );
    if preset && app.dns_setting_hidden() {
        app.note("this router hides its DNS setting");
        return true;
    }
    // A measurement starts only where its panels are on screen.
    if app.view != View::Full || app.help || app.events_open {
        return false;
    }
    match code {
        KeyCode::Char('m') => app.begin_dns_measure(),
        KeyCode::Char('x') if app.dns.stop() => app.note("DNS measurement stopped"),
        KeyCode::Char('x') => app.note("no DNS measurement is running"),
        KeyCode::Char('n') => app.open_form(routwatch::viewers::FormKind::DnsName),
        _ => return false,
    }
    true
}

/// Seconds between reads of this host's route and interface tables while
/// the Network tab is open.
const HOST_REFRESH_SECS: u64 = 5;

fn network_key(app: &mut App, code: KeyCode) -> bool {
    if app.tab != Tab::Network || app.view != View::Full || app.help || app.events_open {
        return false;
    }
    use routwatch::network::view::NetworkPage as P;
    if code == KeyCode::Char('*') {
        app.toggle_recording();
        return true;
    }
    if !app.net.classic
        && app.net.page_kind() == Some(P::Topology)
        && ui::topology::topo_key(app, code)
    {
        return true;
    }
    let n = &mut app.net;
    let pages = routwatch::network::view::PAGES.len();
    let page = n.page_kind();
    match code {
        KeyCode::Left | KeyCode::Right => {
            n.classic = false;
            n.page = (n.page + if code == KeyCode::Left { pages - 1 } else { 1 }) % pages
        }
        KeyCode::Char('c') => n.classic = !n.classic,
        _ if n.classic => return false,
        KeyCode::Char('x')
            if n.replay.is_none() && (n.active().next().is_some() || n.paused_count() > 0) =>
        {
            n.cancel()
        }
        // An advertised cancel with nothing to cancel says so instead of
        // falling through to another key's global meaning.
        KeyCode::Char('x') if matches!(page, Some(P::Latency | P::Diagnostics)) => {
            app.note("nothing is running to cancel")
        }
        KeyCode::Esc if page == Some(P::Speed) && !app.speed_running => {
            app.note("no speed test is running")
        }
        KeyCode::Down | KeyCode::Char('j') if page == Some(P::Speed) => {
            n.history_index = (n.history_index + 1).min(app.history.len().saturating_sub(1))
        }
        KeyCode::Up | KeyCode::Char('k') if page == Some(P::Speed) => {
            n.history_index = n.history_index.saturating_sub(1)
        }
        KeyCode::End if page == Some(P::Speed) => n.history_index = 0,
        // `<` and `>` walk the intervals of the last run; past either end the
        // inspector closes.
        KeyCode::Char('<' | '>') if page == Some(P::Speed) => {
            let len = n.rates.len();
            n.speed_inspect = match (n.speed_inspect, code == KeyCode::Char('<')) {
                _ if len == 0 => None,
                (None, true) => Some(len - 1),
                (None, false) => Some(0),
                (Some(0), true) => None,
                (Some(i), true) => Some(i - 1),
                (Some(i), false) if i + 1 >= len => None,
                (Some(i), false) => Some(i + 1),
            }
        }
        // Overview B starts the selected latency run from its strip.
        KeyCode::Enter if page == Some(P::Overview) && n.replay.is_none() && !app.speed_running => {
            start_or_say(app)
        }
        _ if !matches!(page, Some(P::Latency | P::Correlation | P::Diagnostics)) => return false,
        KeyCode::Up | KeyCode::Char('k') => n.step(-1),
        KeyCode::Down | KeyCode::Char('j') => n.step(1),
        KeyCode::End => {
            n.event = None;
            n.live()
        }
        // `<` and `>` are the approved Correlation B keys; PgUp and PgDn stay.
        // The index walks the whole stream and the window follows the
        // selection, so the selected event is always inside the drawn list.
        KeyCode::PageUp | KeyCode::PageDown | KeyCode::Char('<' | '>')
            if page == Some(P::Correlation) =>
        {
            let stale = app.refresh_ms.max(2000).saturating_mul(3);
            let back = matches!(code, KeyCode::PageUp | KeyCode::Char('<'));
            app.net.step_event(back, stale);
        }
        KeyCode::Char('m' | 'M') if page == Some(P::Latency) => n.cycle_mode(),
        KeyCode::Char('m') if page == Some(P::Correlation) => {
            n.metric = (n.metric + 1) % ui::network::LANES.len()
        }
        KeyCode::Char('f') if page == Some(P::Correlation) => {
            n.filter = n.filter.next();
            // A selection the new filter hides is dropped, never left pointing
            // at an event the list does not draw.
            let stale = app.refresh_ms.max(2000).saturating_mul(3);
            let n = &mut app.net;
            if let Some(k) = n.event {
                if !n.event_list(stale).iter().any(|(i, _)| *i == k) {
                    n.event = None;
                }
            }
        }
        KeyCode::Char('a') if page == Some(P::Diagnostics) => n.attempts_view = !n.attempts_view,
        KeyCode::Char('w') => n.window(),
        KeyCode::Char('f') if page == Some(P::Latency) => {
            n.full_range = !n.full_range;
            n.revision += 1
        }
        KeyCode::Char('n') => n.cycle(false),
        KeyCode::Char('o') => n.cycle(true),
        KeyCode::Char('u') if n.replay.is_none() => {
            app.open_form(routwatch::viewers::FormKind::LatencyRun)
        }
        KeyCode::Enter if n.replay.is_none() && !app.speed_running => start_or_say(app),
        _ => return false,
    }
    true
}

/// Enter on a Network page: the selected run starts, or a preview says it
/// never measures, on the status line every page shows.
fn start_or_say(app: &mut App) {
    if app.net.preview {
        app.note("a preview never starts a measurement");
    }
    app.net.start()
}

/// Prepares a session to replay `frames`. The radio evidence judges gaps and
/// coverage against the pace the reads arrived at, which in a replay is the
/// recording's `--interval`, not this config's poll period. The cells ledger
/// switches to `App::replay_cells`.
fn replay_pace(app: &mut App, frames: &[record::RecordFrame]) {
    if let Some(ms) = record::cadence_ms(frames) {
        app.refresh_ms = ms;
    }
    app.cells_live = None;
    app.cells_seen.clear();
    app.replay_cells = true;
}

/// What a key did to a replay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReplayKey {
    /// End the replay.
    Quit,
    /// Show the next frame now.
    Step,
    /// The screen changed: draw it.
    Draw,
    /// Nothing to draw.
    Nothing,
}

/// The open list's search field is on top.
fn list_searching(app: &App) -> bool {
    app.input
        .as_ref()
        .is_some_and(|i| i.kind == InputKind::ListSearch)
}

/// A key in the list's search field: the list narrows as it is typed, Enter
/// keeps the text, Esc puts the kept one back.
fn list_search_key(app: &mut App, k: KeyEvent) {
    match k.code {
        KeyCode::Esc => app.input = None,
        KeyCode::Enter => {
            if let Some((_, value)) = app.input_take() {
                if let Some(l) = app.list.as_mut() {
                    l.query = value;
                    l.sel = 0;
                    l.pin = None;
                }
                routwatch::viewers::repin(app);
            }
        }
        KeyCode::Backspace => app.input_backspace(),
        KeyCode::Char(c) if !k.modifiers.contains(KeyModifiers::ALT) => app.input_push(c),
        _ => {}
    }
}

/// A key in an open list. Its copy goes through the Clients tab's path.
fn list_step(app: &mut App, code: KeyCode) {
    let page = app.list_page.get();
    if let Some(routwatch::viewers::ListAction::Copy(value)) =
        routwatch::viewers::list_key(app, code, page)
    {
        copy_value(app, &value);
    }
}

/// A key in the `:` menu: closing and moving are done here; a command
/// closes the menu and comes back as the key to press, for the caller's own
/// handler (the live screen's or the replay's).
fn menu_step(app: &mut App, k: KeyEvent) -> Option<KeyEvent> {
    let rows = app.menu.as_ref()?.rows.clone();
    let menu = app.menu.as_mut()?;
    match normalise_key(k.code) {
        KeyCode::Esc | KeyCode::Char(':') => app.menu = None,
        KeyCode::Char('j') | KeyCode::Down => menu.step(1, rows.len()),
        KeyCode::Char('k') | KeyCode::Up => menu.step(-1, rows.len()),
        KeyCode::Enter => match *rows.get(menu.sel)? {
            routwatch::keys::MenuRow::List(kind) => app.open_list(kind),
            routwatch::keys::MenuRow::Key(entry) => {
                app.menu = None;
                match routwatch::viewers::opens_window(app, entry) {
                    Some(routwatch::viewers::Opens::Choice(kind)) => app.open_choice(kind),
                    Some(routwatch::viewers::Opens::Form(kind)) => app.open_form(kind),
                    None => {
                        let (code, mods) = entry.chords.first()?.key_event()?;
                        return Some(KeyEvent::new(code, mods));
                    }
                }
                return None;
            }
        },
        // The key of a command does what Enter on its row does.
        _ => {
            if rows
                .iter()
                .filter_map(|r| r.entry())
                .any(|e| e.matches(k.code, k.modifiers))
            {
                app.menu = None;
                return Some(k);
            }
        }
    }
    None
}

/// The keys of a replay. There is no router and no worker behind it, so only
/// the keys that read the recording answer, through the same table and the
/// same windows as the live screen: Esc closes the window on top before it
/// ends the replay.
fn replay_key(app: &mut App, k: KeyEvent) -> ReplayKey {
    use routwatch::keys::{self, Admit, KeyLayer};
    if k.modifiers.contains(KeyModifiers::CONTROL) && matches!(k.code, KeyCode::Char('c' | 'C')) {
        return ReplayKey::Quit;
    }
    match keys::admit(app, k.code, k.modifiers) {
        Admit::Yes => {}
        Admit::FullView => {
            app.note(keys::FULL_VIEW_NOTE);
            return ReplayKey::Draw;
        }
        Admit::Elsewhere(note) => {
            app.note(keys::moved_note(app, note));
            return ReplayKey::Draw;
        }
        Admit::No => return ReplayKey::Nothing,
    }
    // The help's search owns the keyboard here too: `q` is a letter in it.
    if keys::help_searching(app) {
        help_search_key(app, k);
        return ReplayKey::Draw;
    }
    if list_searching(app) {
        list_search_key(app, k);
        return ReplayKey::Draw;
    }
    let code = normalise_key(k.code);
    if code == KeyCode::Char('q') {
        return ReplayKey::Quit;
    }
    match keys::top_layer(app) {
        KeyLayer::Help => {
            if !help_key(app, code) && switch_tab(app, code) {
                help_follow(app);
            }
            return ReplayKey::Draw;
        }
        KeyLayer::RadioDetails => {
            radio_details_key(app, code);
            return ReplayKey::Draw;
        }
        KeyLayer::Menu => {
            return match menu_step(app, k) {
                Some(run) => replay_key(app, run),
                None => ReplayKey::Draw,
            };
        }
        KeyLayer::List => {
            list_step(app, code);
            return ReplayKey::Draw;
        }
        KeyLayer::Choice => {
            if let Some((c, n)) = routwatch::viewers::choice_key(app, code) {
                for _ in 0..n {
                    replay_key(app, KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
                }
            }
            return ReplayKey::Draw;
        }
        _ => {}
    }
    match code {
        KeyCode::Esc => return ReplayKey::Quit,
        KeyCode::Char(':') => app.open_menu(),
        KeyCode::Char(' ') => app.replay_paused = !app.replay_paused,
        KeyCode::Char('.') => return ReplayKey::Step,
        KeyCode::Char('?') => help_open(app),
        _ => {
            if !switch_tab(app, code) && !radio_details_key(app, code) {
                network_key(app, code);
            }
        }
    }
    ReplayKey::Draw
}

/// Replay recorded frames into the same UI, with no router contact at all.
fn run_replay(
    app: &mut App,
    frames: Vec<record::RecordFrame>,
    speed: u64,
    redact: bool,
) -> Result<(), ApiError> {
    install_stop_handler();
    install_hangup_watchdog();
    install_restore_hook();
    enable_raw_mode().map_err(|e| ApiError::Config(format!("raw mode: {e}")))?;
    let _restore = RestoreOnDrop(Some(restore_terminal));
    let mut stdout = std::io::stdout();
    execute!(stdout, EnterAlternateScreen)
        .map_err(|e| ApiError::Config(format!("alt screen: {e}")))?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal =
        Terminal::new(backend).map_err(|e| ApiError::Config(format!("terminal: {e}")))?;
    let mut layers = ui::kitty::Layers::new(app.net.opt_in || app.bars.opt_in);
    let tick = Duration::from_millis((1000 / speed.max(1)).max(20));
    app.replay_paused = false;
    let mut quit = false;
    let mut idx = 0usize;
    let mut mask = routwatch::report::Redactor::new();
    let mut targets = routwatch::network::radio::TargetMask::default();
    // A failed draw ends the replay the way `q` does; see `run_tui`.
    let mut draw_failed: Option<ApiError> = None;

    while idx < frames.len() && !quit {
        let frame = &frames[idx];
        let snapshot = if redact {
            mask.snapshot(&frame.snapshot)
        } else {
            frame.snapshot.clone()
        };
        let data = frame.network.as_ref();
        let masked = if redact {
            data.map(|a| a.redacted_with(&mut targets))
        } else {
            None
        };
        app.net.replay_frame(frame.at, masked.as_ref().or(data));
        app.on_snapshot(snapshot, 0);
        if let Err(e) = draw_session(&mut terminal, app, &mut layers) {
            draw_failed = Some(e);
            break;
        }

        let mut held = Duration::ZERO;
        while held < tick || app.replay_paused {
            if TERMINATED.load(std::sync::atomic::Ordering::SeqCst) {
                quit = true;
                break;
            }
            // The same wait the live screen uses, for the same reason: the
            // library call could not tell a quiet terminal from a gone one,
            // and a paused replay would wait on a closed window forever.
            const STEP: Duration = Duration::from_millis(50);
            match wait_for_input(Duration::ZERO) {
                InputWait::Gone => {
                    quit = true;
                    break;
                }
                InputWait::Ready | InputWait::TimedOut => match poll_events(Duration::ZERO) {
                    // Readable bytes are not always a whole event: an escape
                    // sequence arrives in pieces, and only the library knows
                    // when one is complete.
                    Ok(true) => match event::read() {
                        Ok(Event::Key(k)) if k.kind == KeyEventKind::Press => {
                            match replay_key(app, k) {
                                ReplayKey::Quit => {
                                    quit = true;
                                    break;
                                }
                                ReplayKey::Step => break,
                                ReplayKey::Draw => {
                                    if let Err(e) = draw_session(&mut terminal, app, &mut layers) {
                                        draw_failed = Some(e);
                                        quit = true;
                                        break;
                                    }
                                }
                                ReplayKey::Nothing => {}
                            }
                        }
                        Ok(Event::Resize(..)) => {
                            if let Err(e) = draw_session(&mut terminal, app, &mut layers) {
                                draw_failed = Some(e);
                                quit = true;
                                break;
                            }
                        }
                        Ok(_) => {}
                        Err(_) => {
                            quit = true;
                            break;
                        }
                    },
                    Ok(false) => match wait_for_input(STEP) {
                        InputWait::Gone => {
                            quit = true;
                            break;
                        }
                        InputWait::TimedOut => held += STEP,
                        _ => {}
                    },
                    Err(_) => {
                        quit = true;
                        break;
                    }
                },
                InputWait::Interrupted => {}
            }
        }
        idx += 1;
    }

    drop(layers);
    release_terminal(terminal);
    drop(_restore);
    if let Some(e) = draw_failed.filter(|_| !screen_gone()) {
        return Err(e);
    }
    // Not `println!`: a replay that ended because its terminal went away has
    // nowhere to print, and a write error there must not turn a clean exit
    // into a panic. A pty returns `EIO` rather than `EPIPE`, so the signal
    // disposition set in `main` does not cover this write.
    let _ = writeln!(
        std::io::stdout(),
        "routwatch: replay finished - {} frames",
        frames.len().min(idx)
    );
    Ok(())
}

/// What a bounded wait on the terminal's input ended with. The loop owns this
/// wait instead of borrowing the event library's: one call cannot both sleep
/// and report a hangup, and a terminal that is gone has to be a state the loop
/// can read rather than an error a sleep swallows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InputWait {
    /// Bytes are waiting on the terminal; read them.
    Ready,
    /// The timeout expired with nothing waiting.
    TimedOut,
    /// A signal arrived during the wait, so the loop re-reads its flags before
    /// deciding anything.
    Interrupted,
    /// The terminal is gone: `POLLHUP` on a closed window or a logout,
    /// `POLLERR` or `POLLNVAL` on a descriptor that cannot be waited on.
    /// Nothing will ever be readable again, so waiting once more would never
    /// return.
    Gone,
}

/// Waits up to `timeout` for the terminal to have input. The verdict belongs to
/// `poll(2)` on the descriptor the screen reads from: it is the only wait that
/// reports a hangup instead of blocking forever on it.
fn wait_for_input(timeout: Duration) -> InputWait {
    if HUNG_UP.load(std::sync::atomic::Ordering::SeqCst) {
        return InputWait::Gone;
    }
    poll_stdin(libc::POLLIN, timeout)
}

/// `event::poll`, behind the window a test can hold open.
fn poll_events(timeout: Duration) -> std::io::Result<bool> {
    hold_race_window();
    event::poll(timeout)
}

/// Waits for a hangup only. `poll(2)` reports `POLLHUP`, `POLLERR` and
/// `POLLNVAL` unasked, so without `POLLIN` a key does not wake this wait.
fn wait_for_hangup(timeout: Duration) -> InputWait {
    poll_stdin(0, timeout)
}

/// Holds the window between the loop's own wait and the library's poll open, so
/// a test can place a hangup inside it. A release build has no such window.
#[cfg(debug_assertions)]
fn hold_race_window() {
    if let Some(ms) = std::env::var("ROUTWATCH_RACE_WINDOW_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
    {
        std::thread::sleep(Duration::from_millis(ms));
    }
}

#[cfg(not(debug_assertions))]
fn hold_race_window() {}

/// Holds the moment between the decision to draw and the draw open, so a test
/// can hang up inside it. The hold writes a marker first: the test hangs up
/// when it reads the marker, so the hangup lands inside the hold on every run.
/// A release build has no such window.
#[cfg(debug_assertions)]
fn hold_pre_draw_window() {
    const PRE_DRAW_MARK: &[u8] = b"\x1b_routwatch-pre-draw\x1b\\";
    if let Some(ms) = std::env::var("ROUTWATCH_PRE_DRAW_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
    {
        let mut out = std::io::stdout();
        let _ = out.write_all(PRE_DRAW_MARK);
        let _ = out.flush();
        std::thread::sleep(Duration::from_millis(ms));
    }
}

#[cfg(not(debug_assertions))]
fn hold_pre_draw_window() {}

/// One `poll(2)` on the screen's input, with the interest the caller needs.
fn poll_stdin(events: libc::c_short, timeout: Duration) -> InputWait {
    poll_fd(libc::STDIN_FILENO, events, timeout)
}

/// One `poll(2)` on `fd`.
fn poll_fd(fd: libc::c_int, events: libc::c_short, timeout: Duration) -> InputWait {
    let mut p = libc::pollfd {
        fd,
        events,
        revents: 0,
    };
    let ms = i32::try_from(timeout.as_millis()).unwrap_or(i32::MAX);
    let rc = unsafe { libc::poll(&mut p, 1, ms) };
    if rc < 0 {
        let err = std::io::Error::last_os_error();
        return if err.kind() == std::io::ErrorKind::Interrupted {
            InputWait::Interrupted
        } else {
            InputWait::Gone
        };
    }
    if rc == 0 {
        return InputWait::TimedOut;
    }
    // A hangup outranks readable bytes: the remaining bytes cannot complete a
    // session whose terminal has already gone, and treating them as input is
    // what kept the loop alive on a dead tty.
    if p.revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0 {
        return InputWait::Gone;
    }
    if p.revents & libc::POLLIN != 0 {
        InputWait::Ready
    } else {
        InputWait::TimedOut
    }
}

/// What one pass over the input queue actually saw. The loop draws once per
/// pass, so a burst of keys must arrive as one pass rather than one per key.
#[derive(Default)]
struct InputPass {
    /// A key or a resize was handled: the screen may be different now.
    handled: bool,
    /// The terminal threw its cells away, so the next frame must repaint all of
    /// them: the diff would otherwise leave holes.
    resized: bool,
    /// The event source errored; the loop stops instead of spinning on it.
    closed: bool,
}

/// Handle every event already waiting, then report what happened. `next`
/// returns `None` once the queue is empty, which is what lets the loop tell
/// "nothing arrived" (sleep) from "keys arrived" (draw now).
fn drain_events(
    app: &mut App,
    tx: &Sender<WorkerCmd>,
    mut next: impl FnMut() -> Option<std::io::Result<Event>>,
) -> InputPass {
    let mut pass = InputPass::default();
    while let Some(res) = next() {
        match res {
            Ok(Event::Key(k)) if k.kind == KeyEventKind::Press => {
                handle_key(app, k, tx);
                pass.handled = true;
            }
            Ok(Event::Resize(_, _)) => pass.resized = true,
            Ok(_) => {}
            Err(_) => {
                pass.closed = true;
                break;
            }
        }
    }
    if pass.handled {
        app.mark_dirty();
    }
    pass
}

/// Whether this pass of the loop owes the terminal a frame. The one second
/// pulse is there for the age text; it must not be what releases a key.
fn frame_due(app: &App, since_paint: Duration) -> bool {
    app.needs_draw || since_paint >= Duration::from_secs(1)
}

fn drain(app: &mut App, rx: &Receiver<Ev>) {
    while let Ok(ev) = rx.try_recv() {
        match ev {
            Ev::Snapshot {
                snap,
                poll_ms,
                stamps,
            } => {
                let tier = routwatch::worker::Tier::Clients;
                let clients_read =
                    stamps.get(tier).is_some() && stamps.get(tier) != app.stamps.get(tier);
                // The tiers this read refreshed: one for a tier read, all of
                // them for a full collect, which the ring files under no tier.
                let read: Vec<_> = routwatch::worker::Tier::ALL
                    .into_iter()
                    .filter(|t| stamps.get(*t).is_some() && stamps.get(*t) != app.stamps.get(*t))
                    .collect();
                if !read.is_empty() {
                    let tier = (read.len() == 1).then(|| read[0]);
                    app.reads.push(tier, poll_ms);
                }
                app.stamps = stamps;
                app.on_snapshot(*snap, poll_ms);
                if clients_read {
                    app.note_clients_read();
                }
            }
            Ev::Session(s) => app.session = s,
            Ev::Error(e) => app.on_error(e),
            Ev::Write(state) => app.settle_write(state),
            Ev::Ping(run, outcome) => app.set_ping(run, outcome),
            Ev::SpeedProgress(id, p) => app.on_speed_progress(id, p),
            Ev::SpeedDone(id, res) => app.on_speed_done(id, res.map(|b| *b)),
            Ev::Extras(extras) => app.on_extras(*extras),
            Ev::SmsPage {
                page,
                messages,
                total,
                error,
            } => app.on_sms_page(page, messages, total, error),
            Ev::SmsReport(report) => app.on_sms_report(&report),
            Ev::Phase { phase, state } => app.on_phase(phase, state),
            Ev::Notice(msg) => {
                app.note(msg.clone());
                app.log(routwatch::app::LogLevel::Info, msg);
            }
        }
    }
    // Every frame checks the budget: a thread that died without answering must
    // not leave the panel spinning.
    app.speed_watchdog();
}

/// The radio details overlay only reads. `d` opens it on Align, Signal or
/// Bands in the full view when no other overlay is up; while it is open it
/// owns every key except `q`, so nothing typed there reaches the worker.
/// Returns whether the key was spent here.
fn radio_details_key(app: &mut App, code: KeyCode) -> bool {
    if !app.radio_details {
        if code == KeyCode::Char('d') && app.radio_details_ready() {
            app.radio_details = true;
            app.radio_details_off = 0;
            return true;
        }
        return false;
    }
    match code {
        KeyCode::Char('q') => return false,
        KeyCode::Char('d') | KeyCode::Esc => app.radio_details = false,
        KeyCode::Char('j') | KeyCode::Down => {
            app.radio_details_off = (app.radio_details_off + 1).min(app.radio_details_max.get());
        }
        KeyCode::Char('k') | KeyCode::Up => {
            app.radio_details_off = app.radio_details_off.saturating_sub(1);
        }
        KeyCode::Tab => app.select_tab(app.tab.next()),
        KeyCode::BackTab => app.select_tab(app.tab.prev()),
        KeyCode::Char(d @ '0'..='9') => {
            if let Some(tab) = Tab::from_key(d) {
                app.select_tab(tab)
            }
        }
        _ => {}
    }
    if !app.on_radio_tab() {
        app.radio_details = false;
    }
    true
}

/// `u` on Bands: stage the write that puts back what the last apply replaced.
fn band_undo_key(app: &mut App) {
    // The revert is a write like any other: `u` stages the payload the
    // device carried before the apply and opens the same confirmation `a`
    // does; only `y` sends it. It goes out forced, because the apply it
    // undoes has already landed and the device therefore matches the payload.
    // A failed write says nothing about what the device carries now, so it
    // offers no revert: the point would be written blind. A read-only
    // session gets the tick list back and no review, since `y` could not
    // send it.
    let blocked =
        !app.allow_write || app.write.is_busy() || matches!(app.write, WriteState::Failed { .. });
    let write_back = if blocked {
        None
    } else {
        app.undo_payload().zip(app.undo_intent())
    };
    match (write_back, app.band_undo()) {
        (Some((payload, intent)), Some(label)) => {
            app.stage_undo_write(payload, intent);
            app.note(format!("{label} · review, then y to write it back"));
        }
        (_, Some(label)) if !app.allow_write && app.undo_full.is_some() => {
            app.note(format!("{label} · {}", worker::WRITES_OFF));
            if app.write.is_settled() {
                app.settle_write(WriteState::Idle);
            }
        }
        // The point exists but the write cannot go out: say which of the two
        // stopped it rather than pretend the revert happened.
        (_, Some(label)) => {
            let why = if app.write.is_busy() {
                "a write is in flight, nothing staged"
            } else if matches!(app.write, WriteState::Failed { .. }) {
                "the last write failed, nothing staged"
            } else {
                "tick list only, nothing staged"
            };
            app.note(format!("{label} · {why}"));
            if app.write.is_settled() {
                app.settle_write(WriteState::Idle);
            }
        }
        // Two different facts: an old point with no usable band, versus no
        // point at all.
        (_, None) if app.undo_mask.is_some() => {
            app.note("undo point has no band this device lists")
        }
        (_, None) => app.note("nothing to undo: no apply yet this session"),
    }
}

/// The answers of the confirmation on screen; the table admits only those.
fn confirm_key(app: &mut App, code: KeyCode, tx: &Sender<WorkerCmd>) {
    use routwatch::keys::Confirm;
    let yes = matches!(code, KeyCode::Char('y') | KeyCode::Enter);
    match routwatch::keys::confirm(app) {
        // The speed test spends data, so it asks once.
        Some(Confirm::Speed) => {
            if yes {
                let (id, cfg, cancel) = app.start_speed_test();
                // The clamped copy the modal printed, and the flag the thread
                // polls: no third source of truth.
                let host = cfg.ping_host.clone();
                let _ = tx.send(WorkerCmd::SpeedTest(cfg, host, id, cancel));
                app.note("speed test started · its bytes count in the router's month total");
            } else {
                app.speed_confirm = false;
            }
        }
        Some(Confirm::Write) => {
            if yes {
                send_apply(app, tx)
            } else {
                app.cancel_confirm()
            }
        }
        Some(Confirm::Reset) => {
            if yes {
                reset_budget(app)
            } else {
                app.reset_confirm = false
            }
        }
        Some(Confirm::Sms) => {
            if code == KeyCode::Char('y') {
                if let Some(plan) = app.sms_take_plan() {
                    app.sms.busy = true;
                    let _ = tx.send(WorkerCmd::SmsOp(plan));
                }
            } else {
                app.sms_cancel();
            }
        }
        // Deleting a preset only rewrites the local config file.
        Some(Confirm::Preset) => {
            let at = app.preset_delete.take();
            if code == KeyCode::Char('y') {
                app.preset_cursor = at;
                match app.band_preset_delete() {
                    Some(preset) => match persist_presets(app) {
                        Ok(path) => app.note(format!(
                            "preset {} deleted from {}",
                            preset.name,
                            path.display()
                        )),
                        Err(e) => app.note(format!(
                            "preset {} removed for this session only: {e}",
                            preset.name
                        )),
                    },
                    None => app.note("no preset selected: n cycles them"),
                }
            }
        }
        None => {}
    }
}

/// The budget reset is local, so it gets its own small confirm instead of
/// borrowing the router-write modal.
fn reset_budget(app: &mut App) {
    match app.reset_sample() {
        Ok((total, has_quota)) => {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            routwatch::usage::reset(&mut app.usage, now, total, has_quota);
            app.usage_dirty = true;
            // `note` replaces the previous message, so it is written
            // once, after the save attempt: a failure must not be
            // overwritten by a success line.
            match app.usage_path.clone() {
                Some(path) => match routwatch::usage::save(&path, &app.usage) {
                    Ok(()) => {
                        app.usage_dirty = false;
                        app.note("budget baseline reset");
                    }
                    Err(e) => app.note(format!("usage not saved: {e}")),
                },
                None => app.note("baseline reset · read-only session: not saved"),
            }
            app.reset_confirm = false;
        }
        Err(why) => {
            app.reset_confirm = false;
            app.note(why);
        }
    }
}

/// The settings overlay: appearance and polling only.
fn settings_key(app: &mut App, code: KeyCode, tx: &Sender<WorkerCmd>) {
    match code {
        KeyCode::Esc | KeyCode::Char(',' | 's') => app.settings_open = false,
        KeyCode::Char('t') => {
            app.theme = routwatch::theme::cycle(&app.theme.id);
            app.note(format!("theme {} · w saves", app.theme.id));
        }
        KeyCode::Char('v') => app.view = app.view.next(),
        KeyCode::Char('[') => {
            app.adjust_refresh(-500);
            let _ = tx.send(WorkerCmd::SetInterval(app.refresh_ms));
        }
        KeyCode::Char(']') => {
            app.adjust_refresh(500);
            let _ = tx.send(WorkerCmd::SetInterval(app.refresh_ms));
        }
        KeyCode::Char('-') => app.adjust_budget(-10.0),
        KeyCode::Char('+') => app.adjust_budget(10.0),
        KeyCode::Char('w') => save_settings(app),
        KeyCode::Char('i') => app.report_identity = !app.report_identity,
        KeyCode::Up | KeyCode::Char('k') => app.settings_sel = app.settings_sel.saturating_sub(1),
        KeyCode::Down | KeyCode::Char('j') => {
            app.settings_sel = (app.settings_sel + 1).min(routwatch::ui::SETTINGS_SAVE)
        }
        // The selected setting's own key, backwards by going around.
        KeyCode::Left | KeyCode::Right => {
            let back = code == KeyCode::Left;
            let (key, presses) = match (app.settings_sel, back) {
                (0, true) => ('t', routwatch::theme::names().len() - 1),
                (0, false) => ('t', 1),
                (1, true) => ('v', View::ALL.len() - 1),
                (1, false) => ('v', 1),
                (2, true) => ('[', 1),
                (2, false) => (']', 1),
                (3, true) => ('-', 1),
                (3, false) => ('+', 1),
                (4, _) => ('i', 1),
                _ => return,
            };
            for _ in 0..presses {
                settings_key(app, KeyCode::Char(key), tx);
            }
        }
        KeyCode::Enter if app.settings_sel == 0 => {
            app.open_choice(routwatch::viewers::ChoiceKind::Theme)
        }
        KeyCode::Enter if app.settings_sel == routwatch::ui::SETTINGS_SAVE => save_settings(app),
        _ => {}
    }
}

/// Tab, Shift+Tab and the digits inside the help or the feed change the
/// section under the window and send exactly what they send without it, so a
/// window never adds a request of its own.
fn overlay_switch(app: &mut App, code: KeyCode, tx: &Sender<WorkerCmd>) -> bool {
    let switched = switch_tab(app, code);
    if switched && matches!(code, KeyCode::Char('0'..='9')) {
        tab_extras(app, tx);
    }
    switched
}

/// Tab, Shift+Tab or a digit: the section changes, nothing is read.
fn switch_tab(app: &mut App, code: KeyCode) -> bool {
    match code {
        KeyCode::Tab => app.select_tab(app.tab.next()),
        KeyCode::BackTab => app.select_tab(app.tab.prev()),
        KeyCode::Char(d @ '0'..='9') => match Tab::from_key(d) {
            Some(tab) => app.select_tab(tab),
            None => return false,
        },
        _ => return false,
    }
    true
}

/// SMS, Device and Align draw the extras: a digit that reaches one of them
/// reads them once.
fn tab_extras(app: &mut App, tx: &Sender<WorkerCmd>) {
    if matches!(app.tab, Tab::Sms | Tab::Device | Tab::Align) && app.needs_extras() {
        let _ = tx.send(WorkerCmd::Extras);
        app.mark_extras_requested();
    }
}

/// The help row a section opens on, in the list this session draws: the
/// first key under the tab's heading.
fn help_section(app: &App) -> u16 {
    let rows = routwatch::ui::help::rows_for(app.net.replay.is_some());
    routwatch::ui::help::section_row_in(&rows, app.tab) + 1
}

/// `?` from the screen: This page where its keys answer, else All keys on the
/// tab in view, its heading at the top of the window.
fn help_open(app: &mut App) {
    use routwatch::app::HelpPart;
    app.help = true;
    app.help_part = if routwatch::keys::help_has_page(app) {
        HelpPart::Page
    } else {
        HelpPart::Keys
    };
    help_follow(app);
}

/// The help follows a tab switch or a change of section: This page from its
/// first step or key, Metrics on the entry it holds (its first on a change
/// of section), All keys from the tab's heading. An explanation starts at
/// its first line.
fn help_follow(app: &mut App) {
    use routwatch::app::HelpPart;
    app.help_part = routwatch::ui::help::shown_part(app);
    let rows = routwatch::ui::help::selectable_rows(app);
    let first = rows.iter().position(|s| *s).unwrap_or(0) as u16;
    app.help_off = match app.help_part {
        HelpPart::Page => routwatch::ui::help::page_start(app),
        HelpPart::Metrics if rows.get(app.help_off as usize) == Some(&true) => app.help_off,
        HelpPart::Metrics => first,
        HelpPart::Keys => help_section(app),
    };
    // This page and Metrics start at the top; All keys at the tab's heading.
    app.help_top.set(match app.help_part {
        HelpPart::Page | HelpPart::Metrics => 0,
        HelpPart::Keys => routwatch::ui::help::TOP_OF_SECTION,
    });
    app.help_detail = 0;
    app.help_detail_left.set(0);
}

/// A key in the help's search field: letters type, the arrows move the
/// result, Enter opens it where it lives, Esc returns to the row the search
/// began on. The text goes with the field.
fn help_search_key(app: &mut App, k: KeyEvent) {
    use routwatch::app::HelpPart;
    match k.code {
        KeyCode::Up => app.help_hit = app.help_hit.saturating_sub(1),
        KeyCode::Down => {
            let query = app
                .input
                .as_ref()
                .map_or(String::new(), |i| i.value.clone());
            let n = routwatch::ui::help::help_hits(app, &query).len() as u16;
            app.help_hit = (app.help_hit + 1).min(n.saturating_sub(1));
        }
        KeyCode::Enter => {
            let query = app
                .input
                .as_ref()
                .map_or(String::new(), |i| i.value.clone());
            let hits = routwatch::ui::help::help_hits(app, &query);
            let Some(hit) = hits.get(app.help_hit as usize).cloned() else {
                return;
            };
            app.input = None;
            app.help_back = None;
            app.help_part = hit.part;
            app.help_off = hit.row;
            help_land(app);
        }
        KeyCode::Esc => {
            app.input = None;
            let (part, off) = app.help_back.take().unwrap_or((HelpPart::Keys, 0));
            app.help_part = part;
            app.help_off = off;
            help_land(app);
        }
        KeyCode::Backspace => {
            app.input_backspace();
            app.help_hit = 0;
        }
        KeyCode::Char(c) if !k.modifiers.contains(KeyModifiers::ALT) => {
            app.input_push(c);
            app.help_hit = 0;
        }
        _ => {}
    }
}

/// The help shows a chosen row of a section: the window finds it, and an
/// explanation starts at its first line.
fn help_land(app: &mut App) {
    app.help_top.set(match app.help_part {
        routwatch::app::HelpPart::Metrics => 0,
        _ => routwatch::ui::help::TOP_OF_SECTION,
    });
    app.help_detail = 0;
    app.help_detail_left.set(0);
}

/// The keys the help screen owns; false for a key it leaves to the tab switch.
fn help_key(app: &mut App, code: KeyCode) -> bool {
    let page = app.help_cap.get().max(1) as i16;
    match code {
        KeyCode::Char('j') | KeyCode::Down => help_move(app, 1),
        KeyCode::Char('k') | KeyCode::Up => help_move(app, -1),
        KeyCode::PageDown => help_move(app, page),
        KeyCode::PageUp => help_move(app, -page),
        KeyCode::Char('?') | KeyCode::Esc => app.help = false,
        KeyCode::Left | KeyCode::Right => {
            let parts = routwatch::ui::help::offered_parts(app);
            let now = routwatch::ui::help::shown_part(app);
            let at = parts.iter().position(|p| *p == now).unwrap_or(0);
            let next = if code == KeyCode::Right {
                (at + 1) % parts.len()
            } else {
                (at + parts.len() - 1) % parts.len()
            };
            app.help_part = parts[next];
            // A change of section starts on its first row.
            app.help_off = 0;
            help_follow(app);
        }
        KeyCode::Char('/') => {
            app.help_back = Some((routwatch::ui::help::shown_part(app), app.help_off));
            app.help_hit = 0;
            app.help_top.set(0);
            app.open_input(routwatch::app::InputKind::HelpSearch);
        }
        KeyCode::Enter if routwatch::keys::help_enter_opens(app) => {
            use routwatch::ui::help::HelpItem;
            if let Some(HelpItem::Goto { page, .. }) = routwatch::ui::help::selected_item(app) {
                // Another Network page, with the help still open on it.
                routwatch::help_pages::show_page(app, page);
                app.help_part = routwatch::app::HelpPart::Page;
                help_follow(app);
            } else if let Some(id) = routwatch::ui::help::selected_metric(app) {
                app.help_part = routwatch::app::HelpPart::Metrics;
                app.help_off = routwatch::ui::help::metric_row(id);
                help_follow(app);
            }
        }
        _ => return false,
    }
    true
}

/// Ping `host` from this machine, checked already, and keep it first among
/// the session's hosts.
fn start_ping(app: &mut App, tx: &Sender<WorkerCmd>, host: String) {
    let run = app.ping_runs.begin();
    let _ = tx.send(WorkerCmd::Ping(run, host.clone()));
    app.note(format!("pinging {host}…"));
    app.ping_hosts.retain(|h| *h != host);
    app.ping_hosts.insert(0, host);
    app.ping_hosts.truncate(routwatch::app::PING_HOSTS);
}

fn handle_key(app: &mut App, k: KeyEvent, tx: &Sender<WorkerCmd>) {
    use routwatch::keys::{self, Admit, KeyLayer};
    // Ctrl+C leaves from every window, a text field included. A write in
    // flight owns it too: quitting mid-write leaves the router with a change
    // nobody read back, so the key says so instead.
    if k.modifiers.contains(KeyModifiers::CONTROL) && matches!(k.code, KeyCode::Char('c' | 'C')) {
        if app.write.is_busy() {
            app.note("a write is in progress; wait for it to settle");
        } else {
            app.quit = true;
        }
        return;
    }
    // Only the top window takes a key, and only a key a row of the table
    // names for it; outside the full view a tab key says why it is idle.
    match keys::admit(app, k.code, k.modifiers) {
        Admit::Yes => {}
        Admit::FullView => {
            app.note(keys::FULL_VIEW_NOTE);
            return;
        }
        // Before any handler: `T` here must not reach the theme's `t`.
        Admit::Elsewhere(note) => {
            app.note(keys::moved_note(app, note));
            return;
        }
        Admit::No => return,
    }
    let layer = keys::top_layer(app);
    // Letters answer in either case: the reference tools (syswatch, diskwatch)
    // accept `v` exactly like `V`. Shift keeps its own meaning where one exists
    // (D = DNS reset, R = lazy extras), read from the flag or from an
    // upper-case letter, since a terminal can send either.
    let code = normalise_key(k.code);
    let shift = k.modifiers.contains(KeyModifiers::SHIFT)
        || matches!(k.code, KeyCode::Char(c) if c.is_ascii_uppercase());

    // A text field owns the keyboard: `q` and the digits are letters here.
    if layer == KeyLayer::Input && keys::help_searching(app) {
        help_search_key(app, k);
        return;
    }
    if list_searching(app) {
        list_search_key(app, k);
        return;
    }
    if layer == KeyLayer::Input {
        match k.code {
            KeyCode::Esc => app.input = None,
            KeyCode::Enter => {
                if let Some((kind, value)) = app.input_take() {
                    match kind {
                        InputKind::Target => {
                            if let Err(e) = app.net.target(&value) {
                                app.note(e)
                            }
                        }
                        InputKind::PingHost => {
                            if let Err(e) = routwatch::network::probe::validate_target(&value) {
                                app.note(e);
                            } else {
                                start_ping(app, tx, value);
                            }
                        }
                        InputKind::Dns => {
                            if let Err(e) = app.begin_dns_confirm(&value) {
                                app.note(e);
                            }
                        }
                        InputKind::DnsTestName => {
                            match routwatch::network::dns::check_test_name(&value) {
                                Ok(name) => {
                                    app.note(format!("test name {name} · m measures"));
                                    app.dns.name = name;
                                }
                                Err(e) => app.note(e),
                            }
                        }
                        InputKind::ClientSearch => {
                            app.client_query = value.trim().to_string();
                        }
                        // help_search_key and list_search_key take these
                        // kinds earlier in handle_key; this arm is unreached.
                        InputKind::HelpSearch | InputKind::ListSearch => {}
                        InputKind::RestartConfirm => {
                            if !app.allow_write {
                                app.note(format!("restart not sent: {}", worker::WRITES_OFF));
                            } else if routwatch::app::restart_allowed(&value) {
                                let _ = tx.send(WorkerCmd::Restart);
                                app.note("restart sent - waiting for the router");
                            } else {
                                app.note(format!(
                                    "not sent: type {} exactly to restart",
                                    App::restart_word()
                                ));
                            }
                        }
                    }
                }
            }
            KeyCode::Backspace => app.input_backspace(),
            // A lone Esc followed immediately by a character can arrive as Alt+char;
            // never let that write into the field.
            KeyCode::Char(c) if !k.modifiers.contains(KeyModifiers::ALT) => app.input_push(c),
            _ => {}
        }
        return;
    }

    // `q` leaves every other window the table lets it reach; a form's text
    // field takes it as a letter, so the form reads its keys first.
    if layer == KeyLayer::Form {
        let act = if routwatch::viewers::form_typing(app) {
            routwatch::viewers::form_key(app, k.code)
        } else if code == KeyCode::Char('q') {
            app.quit = true;
            None
        } else {
            routwatch::viewers::form_key(app, code)
        };
        match act {
            Some(routwatch::viewers::FormAction::Ping(host)) => start_ping(app, tx, host),
            // The form sends it only with the word and --allow-write.
            Some(routwatch::viewers::FormAction::Restart) => {
                let _ = tx.send(WorkerCmd::Restart);
                app.note("restart sent - waiting for the router");
            }
            None => {}
        }
        return;
    }
    if code == KeyCode::Char('q') {
        app.quit = true;
        return;
    }
    match layer {
        KeyLayer::Confirm => {
            confirm_key(app, code, tx);
            return;
        }
        // A settled write holds the next key so its banner is dismissed on
        // purpose; `u` on Bands belongs to the verdict it undoes.
        KeyLayer::Settled => {
            if code == KeyCode::Char('u') {
                band_undo_key(app);
            } else {
                app.settle_write(WriteState::Idle);
            }
            return;
        }
        KeyLayer::Settings => {
            settings_key(app, code, tx);
            return;
        }
        // A command chosen in the menu is pressed after the menu closes, so
        // it meets the same table, confirmations and reviews as a direct key.
        KeyLayer::Menu => {
            if let Some(run) = menu_step(app, k) {
                handle_key(app, run, tx);
            }
            return;
        }
        KeyLayer::List => {
            list_step(app, code);
            return;
        }
        // The help keeps its window over the section in view: Tab and the
        // digits move both, so it shows the new section's keys.
        KeyLayer::Help => {
            if !help_key(app, code) && overlay_switch(app, code, tx) {
                help_follow(app);
            }
            return;
        }
        // The detail box is a layer over the feed: the keys that close the
        // feed close the box first, so one press never leaves the tab.
        KeyLayer::Events => {
            match code {
                KeyCode::Char('i') | KeyCode::Esc => {
                    if app.detail_open {
                        app.detail_open = false;
                    } else {
                        app.events_open = false;
                    }
                }
                KeyCode::Enter => app.detail_open = !app.detail_open,
                KeyCode::Char(' ') => {
                    app.events_paused = !app.events_paused;
                    if !app.events_paused {
                        app.events_back = 0;
                    }
                }
                KeyCode::Char('j') | KeyCode::Down => app.event_move(1),
                KeyCode::Char('k') | KeyCode::Up => app.event_move(-1),
                _ => {
                    overlay_switch(app, code, tx);
                }
            }
            return;
        }
        KeyLayer::RadioDetails => {
            radio_details_key(app, code);
            return;
        }
        KeyLayer::Busy => return,
        KeyLayer::Choice => {
            if let Some((c, n)) = routwatch::viewers::choice_key(app, code) {
                for _ in 0..n {
                    handle_key(app, KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE), tx);
                }
            }
            return;
        }
        // A form took its keys above, before the q check.
        KeyLayer::Input | KeyLayer::Form | KeyLayer::Base => {}
    }

    // The screen itself. `Esc` stops a running test before a section reads it.
    if app.speed_running && code == KeyCode::Esc {
        app.cancel_speed_test();
        return;
    }
    if code == KeyCode::Char(':') {
        app.open_menu();
        return;
    }
    if app.tab == Tab::Bands && code == KeyCode::Char('u') {
        band_undo_key(app);
        return;
    }
    let on_bands = app.tab == Tab::Bands;
    let on_sms = app.tab == Tab::Sms;

    if radio_details_key(app, code) {
        return;
    }

    if network_key(app, code) || dns_key(app, code) {
        return;
    }
    match code {
        KeyCode::Char('i') => {
            app.events_open = true;
            app.detail_open = false;
            app.events_paused = false;
            app.events_back = 0;
        }
        // `T` is a deliberate two-key gesture: the test spends the user's data.
        KeyCode::Char('t') if shift && app.tab == Tab::Network => {
            app.begin_speed_test();
        }
        // The theme is an appearance key: it answers from any section, and the
        // settings overlay keeps its own `t` so the row there still works.
        KeyCode::Char('t') => {
            app.theme = routwatch::theme::cycle(&app.theme.id);
            app.note(format!(
                "theme {}{}",
                app.theme.id,
                if app.settings_open { " · w saves" } else { "" }
            ));
        }
        // The strip is the only thing the Align tab draws to a scale, so the
        // key belongs to that tab and answers nowhere else.
        KeyCode::Char('h') if app.tab == Tab::Align => {
            app.align_scale_absolute = !app.align_scale_absolute;
            app.note(
                if app.align_scale_absolute {
                    "strip scale · the whole SINR range"
                } else {
                    "strip scale · the window's own reads"
                }
                .to_string(),
            );
        }
        KeyCode::Char('?') => help_open(app),
        KeyCode::Esc if app.tab == Tab::Clients && app.client_narrowed() => {
            app.client_clear();
            app.note("clients: search and filter cleared");
        }
        KeyCode::Char('v') => app.cycle_view(),
        KeyCode::Char('l') => app.toggle_lite(),
        KeyCode::Char('r') if shift && matches!(app.tab, Tab::Sms | Tab::Device) => {
            let _ = tx.send(WorkerCmd::Extras);
            app.mark_extras_requested();
            app.note("reading inbox + SIM state…");
        }
        KeyCode::Char('r') => {
            let _ = tx.send(WorkerCmd::Refresh);
        }
        KeyCode::Char('e') if matches!(app.tab, Tab::Sms | Tab::Device) => {
            let _ = tx.send(WorkerCmd::Extras);
            app.mark_extras_requested();
            app.note("reading inbox + SIM state…");
        }
        // Must stay AFTER the SMS/Device arm above: those two sections own `e`.
        KeyCode::Char('e') => export_report(app),
        // Two keys, one job each: `p` pings (the table admits it on Speed &
        // Quality and in Classic), `P` pauses from any section. Shift
        // represents `P` here because letters are matched case-free.
        KeyCode::Char('p') if shift => {
            app.paused = !app.paused;
            let _ = tx.send(WorkerCmd::Pause(app.paused));
        }
        KeyCode::Char('p') if app.tab != Tab::Sms => {
            app.open_form(routwatch::viewers::FormKind::Ping);
        }
        // --- DNS tab ---
        // A router that hides its DNS setting would refuse the write, so the
        // keys say so instead of opening a review it cannot pass.
        KeyCode::Char('d' | 'z') if app.tab == Tab::Dns && app.dns_setting_hidden() => {
            app.note("this router hides its DNS setting")
        }
        KeyCode::Char('d') if app.tab == Tab::Dns => {
            if shift {
                app.begin_dns_reset();
            } else {
                app.open_form(routwatch::viewers::FormKind::RouterDns);
            }
        }
        KeyCode::Char('z') if app.tab == Tab::Dns => app.begin_dns_reset(),
        // The dashboard's client row opens in the Clients tab, with that client
        // still selected: `enter open` in the panel footer is this arm.
        KeyCode::Enter if app.tab == Tab::Dashboard => {
            if !app.dash_open_client() {
                app.note("no client row to open");
            }
        }
        // Local baseline reset, not a router write: it asks once and never
        // touches the month counters.
        KeyCode::Char('b') if app.tab == Tab::Traffic => app.reset_confirm = true,
        KeyCode::Enter | KeyCode::Char('a') if app.tab == Tab::Dns => {
            // The Custom row opens the form instead of confirming a fixed pair.
            if app.dns_preset_is_custom() {
                app.open_form(routwatch::viewers::FormKind::RouterDns);
            } else {
                app.begin_dns_preset();
            }
        }
        // --- Clients tab: sort / copy ---
        KeyCode::Char('s') if app.tab == Tab::Clients && !shift => {
            app.sort_next();
        }
        // The dashboard's clients panel advertises `s sort` too, and its footer
        // does not print the active key the way the Clients tab does, so the
        // change is announced there instead of left to be noticed in the order.
        KeyCode::Char('s') if app.tab == Tab::Dashboard && !shift => {
            app.sort_next();
            app.note(format!("sorted by {}", app.client_sort.name()));
        }
        // The same panel advertises `f filter`: it narrows the rows to one band.
        KeyCode::Char('f') if app.tab == Tab::Dashboard && !shift => {
            app.dash_filter_next();
            app.note(format!("clients: {} only", app.dash_filter.name()));
        }
        KeyCode::Char('c') if app.tab == Tab::Clients => copy_selected(app),
        KeyCode::Char('f') if app.tab == Tab::Clients && !shift => {
            app.client_filter_next();
            app.note(format!("clients: {}", app.client_filter.name()));
        }
        KeyCode::Char('/') if app.tab == Tab::Clients => app.open_input(InputKind::ClientSearch),
        // --- Device: dump / restart prompt ---
        KeyCode::Char('x') if app.tab == Tab::Device => {
            let path = dump_path();
            app.note(format!("writing dump to {}…", path.display()));
            let _ = tx.send(WorkerCmd::Dump(path));
        }
        KeyCode::Char('b') if app.tab == Tab::Device => {
            app.open_form(routwatch::viewers::FormKind::Reboot);
        }
        // --- Device: Wi-Fi radios. `f` is the first radio the router lists and
        // Shift+F the second. `F` has no case-free alias: lowercase `f` is the
        // first radio. ---
        KeyCode::Char('f') if app.tab == Tab::Device => {
            let slot = usize::from(shift);
            let radios = app
                .extras
                .as_ref()
                .map(|x| x.wifi_radios.clone())
                .unwrap_or_default();
            if !app.allow_write {
                app.note(worker::WRITES_OFF);
            } else if app.write.is_busy() {
                app.note("a write is in flight");
            } else if radios.is_empty() {
                app.note("radio state not read yet: press R");
            } else if let Some(r) = radios.get(slot) {
                match r.enabled {
                    None => app.note(format!("{} reports no state: press R", r.label())),
                    Some(now) => {
                        let on_now = radios.iter().filter(|x| x.enabled == Some(true)).count();
                        app.write = WriteState::Confirming(WriteIntent::SetWifi {
                            index: r.index.clone(),
                            on: !now,
                            last_on: now && on_now == 1,
                        });
                    }
                }
            } else {
                app.note(format!("this router lists {} radio", radios.len()));
            }
        }
        // --- Device: renew the address. A capital W: lowercase w belongs to the
        // settings overlay, and f is the dashboard filter. ---
        KeyCode::Char('w') if shift && app.tab == Tab::Device => {
            if !app.allow_write {
                app.note(worker::WRITES_OFF);
            } else if app.snap.is_none() {
                app.note("no snapshot yet: the confirm has nothing to compare");
            } else {
                app.begin_renew_confirm();
            }
        }
        // --- Bands tab: merge presets (load, save the tick, delete) ---
        KeyCode::Char('n') if on_bands => match app.band_preset_next() {
            Some(name) => {
                let mask = app.band_mask_hex();
                app.note(format!("preset {name} → 0x{mask} (a applies it)"));
            }
            None => app.note("no preset here: s saves the ticked bands"),
        },
        KeyCode::Char('s') if on_bands => match app.band_preset_save() {
            PresetSaved::Saved(preset) => match persist_presets(app) {
                Ok(path) => app.note(format!("merge {} saved to {}", preset.name, path.display())),
                Err(e) => app.note(format!("merge {} not saved: {e}", preset.name)),
            },
            PresetSaved::Duplicate(i) => {
                app.note(format!("that merge is already preset #{}", i + 1))
            }
            PresetSaved::Empty => app.note("tick bands first (space), then s saves the merge"),
        },
        // A deletion asks first and names the preset; `y` deletes it.
        KeyCode::Char('x') if on_bands => match app.preset_cursor {
            Some(i) if i < app.band_presets.len() => app.preset_delete = Some(i),
            _ => app.note("no preset selected: n cycles them"),
        },
        // Settings: `,` is the family convention, `s` works everywhere except the
        // Clients and Dashboard tabs (where it sorts), and Shift+S still opens it
        // in both.
        KeyCode::Char(',') => app.settings_open = true,
        // Refresh period: `[` and `]` work from any view, not only inside the
        // settings overlay (where they also appear).
        KeyCode::Char('[') => {
            app.adjust_refresh(-500);
            let _ = tx.send(WorkerCmd::SetInterval(app.refresh_ms));
        }
        KeyCode::Char(']') => {
            app.adjust_refresh(500);
            let _ = tx.send(WorkerCmd::SetInterval(app.refresh_ms));
        }
        KeyCode::Char('s') => app.settings_open = true,
        // '0' is the tenth tab: the arm must take it, or the key dies here
        // before `tab_from_key` sees it.
        KeyCode::Char(c @ '0'..='9') => {
            if let Some(tab) = ui::tab_from_key(c) {
                // A digit always reaches its section, even from Lite/Dense.
                app.select_tab(tab);
                tab_extras(app, tx);
            }
        }
        KeyCode::Tab => app.select_tab(app.tab.next()),
        KeyCode::BackTab => app.select_tab(app.tab.prev()),
        // --- SMS tab: the reader answers to its own keys and nothing else ---
        KeyCode::Char(' ') if on_sms => {
            app.sms_toggle();
        }
        KeyCode::Char('a') if on_sms => {
            app.sms_select_all();
        }
        KeyCode::Char('d') if on_sms => {
            if app.sms_plan_delete(false).is_none() {
                if let Some(why) = app.sms_plan_refusal() {
                    app.note(why);
                }
            }
        }
        KeyCode::Char('m') if on_sms => {
            if app.sms_plan_mark_read().is_none() {
                if let Some(why) = app.sms_plan_refusal() {
                    app.note(why);
                }
            }
        }
        KeyCode::Char('n') if on_sms => {
            if app.sms_page_next() {
                let _ = tx.send(WorkerCmd::SmsList(app.sms.page));
            }
        }
        KeyCode::Char('p') if on_sms => {
            if app.sms_page_prev() {
                let _ = tx.send(WorkerCmd::SmsList(app.sms.page));
            }
        }
        KeyCode::Enter | KeyCode::Char('o') if on_sms => {
            if !app.sms_open() {
                app.note("no message under the cursor");
            }
        }
        KeyCode::Esc if on_sms => {
            app.sms_close();
        }
        KeyCode::PageDown if on_sms => app.sms_scroll(8),
        KeyCode::PageUp if on_sms => app.sms_scroll(-8),
        // --- Bands tab ---
        KeyCode::Char(' ') if on_bands => {
            app.band_toggle();
        }
        KeyCode::Char('m') if on_bands => {
            app.cycle_mode();
        }
        KeyCode::Char('o') if on_bands => {
            app.cycle_option();
        }
        KeyCode::Char('a') if on_bands => {
            app.begin_confirm();
        }
        // --- selection movement ---
        KeyCode::Down | KeyCode::Char('j') => {
            if on_sms {
                app.sms_move(1);
            } else if on_bands {
                app.band_cursor_move(1);
            } else if app.tab == Tab::Dns {
                app.dns_preset_move(1);
            } else if app.tab == Tab::Dashboard {
                app.dash_cursor(1);
            } else if app.tab == Tab::Clients {
                app.client_cursor(1);
            }
        }
        KeyCode::Up | KeyCode::Char('k') => {
            if on_sms {
                app.sms_move(-1);
            } else if on_bands {
                app.band_cursor_move(-1);
            } else if app.tab == Tab::Dns {
                app.dns_preset_move(-1);
            } else if app.tab == Tab::Dashboard {
                app.dash_cursor(-1);
            } else if app.tab == Tab::Clients {
                app.client_cursor(-1);
            }
        }
        _ => {}
    }
}

/// Move the help selection by `delta` selectable rows, headings skipped, and
/// stop on the first and the last one.
fn help_move(app: &mut App, delta: i16) {
    routwatch::ui::help::step_selection(app, delta);
}

/// Letters are matched case-insensitively: `v` must do what `V` does, like the
/// reference tools. Digits, arrows and modifiers pass through untouched.
fn normalise_key(code: KeyCode) -> KeyCode {
    match code {
        KeyCode::Char(c) if c.is_ascii_alphabetic() => KeyCode::Char(c.to_ascii_lowercase()),
        other => other,
    }
}

#[cfg(test)]
thread_local! {
    /// A test can switch off the side effects a key can have outside the
    /// router: the report file, the clipboard and the config writes. Each
    /// then notes what it would have done. Never set outside the tests.
    static KEY_SANDBOX: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
fn key_sandbox() -> bool {
    KEY_SANDBOX.with(|s| s.get())
}

#[cfg(not(test))]
fn key_sandbox() -> bool {
    false
}

/// Persist the appearance/polling settings the overlay exposes.
fn save_settings(app: &mut App) {
    if key_sandbox() {
        app.note("sandbox: settings not saved");
        return;
    }
    let result = routwatch::config::load(app.config_path.clone()).and_then(|mut cfg| {
        cfg.app.theme = app.theme.id.clone();
        cfg.app.view = app.view.name().to_string();
        cfg.app.graph_style = app.graph.name().to_string();
        cfg.app.refresh_ms = app.refresh_ms;
        cfg.app.budget_gb = app.budget_gb as u64;
        cfg.app.report_identity = app.report_identity;
        routwatch::config::save(app.config_path.clone(), &cfg)
    });
    match result {
        Ok(path) => app.note(format!("settings saved to {}", path.display())),
        Err(e) => app.note(format!("save failed: {e}")),
    }
}

/// Write the merge presets back into config.toml (0600, through `config::save`).
fn persist_presets(app: &mut App) -> Result<std::path::PathBuf, String> {
    if key_sandbox() {
        return Err("sandbox: config not written".into());
    }
    routwatch::config::load(app.config_path.clone())
        .and_then(|mut cfg| {
            cfg.app.presets = Some(app.band_presets.clone());
            routwatch::config::save(app.config_path.clone(), &cfg)
        })
        .map_err(|e| e.to_string())
}

/// `e`: write the last sample as a Markdown report. Redacted unless the user
/// opted into identity (`--report-identity`, the config key, or `i` in settings).
fn export_report(app: &mut App) {
    if key_sandbox() {
        app.note("sandbox: report not written");
        return;
    }
    let Some(snap) = app.snap.clone() else {
        app.note("no sample yet - nothing to report");
        return;
    };
    let Some(dir) = routwatch::report::dir() else {
        app.note("no data directory; report not written");
        return;
    };
    let when = routwatch::record::now_unix();
    let redaction = app.report_redaction();
    let mode = if redaction.identity {
        "full"
    } else {
        "redacted"
    };
    match routwatch::report::write(&snap, &dir, when, redaction) {
        Ok(path) => {
            app.note(format!("{mode} report written: {}", path.display()));
            app.log(
                routwatch::app::LogLevel::Info,
                format!("report ({mode}): {}", path.display()),
            );
        }
        Err(e) => app.note(format!("report failed: {e}")),
    }
}

fn dump_path() -> std::path::PathBuf {
    let base = dirs::data_dir()
        .unwrap_or_else(|| std::path::PathBuf::from("."))
        .join("routwatch");
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    base.join(format!("dump-{stamp}.json"))
}

/// Copy text through whichever clipboard tool this desktop ships.
///
/// Wayland has `wl-copy`, X11 has `xclip` or `xsel`, and a bare server has
/// none - so the first one present wins instead of assuming a compositor.
/// Returns the tool that accepted the text.
fn clipboard_copy(text: &str) -> Option<&'static str> {
    use std::io::Write as _;
    let attempts: [(&str, &[&str]); 3] = [
        ("wl-copy", &[]),
        ("xclip", &["-selection", "clipboard"]),
        ("xsel", &["--input", "--clipboard"]),
    ];
    for (tool, args) in attempts {
        let Ok(mut child) = std::process::Command::new(tool)
            .args(args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        else {
            continue; // not installed on this distro/desktop: try the next
        };
        let wrote = child
            .stdin
            .as_mut()
            .map(|stdin| stdin.write_all(text.as_bytes()).is_ok())
            .unwrap_or(false);
        if wrote && child.wait().map(|st| st.success()).unwrap_or(false) {
            return Some(tool);
        }
    }
    None
}

/// Copy the selected client's MAC (or IP) with wl-copy/xclip/xsel.
fn copy_selected(app: &mut App) {
    let picked = {
        let rows = routwatch::ui::hosts_view::host_rows(app);
        app.selected_host(&rows).map(|idx| {
            rows.get(idx)
                .and_then(|r| r.mac().or(r.ip()).map(str::to_string))
        })
    };
    let Some(value) = picked else {
        app.note("no client selected");
        return;
    };
    let Some(value) = value else {
        app.note("selected client has no MAC/IP");
        return;
    };
    copy_value(app, &value);
}

/// Copy `value` to the clipboard and say which tool took it, or why not.
fn copy_value(app: &mut App, value: &str) {
    if key_sandbox() {
        app.note(format!("sandbox: {value} not copied"));
        return;
    }
    match clipboard_copy(value) {
        Some(tool) => app.note(format!("copied {value} ({tool})")),
        None => app.note(format!(
            "clipboard unavailable (install wl-clipboard or xclip) · {value}"
        )),
    }
}

/// Hand the confirmed intent to the router thread and show it as in flight
/// immediately, so the UI never looks idle while a write is queued.
fn send_apply(app: &mut App, tx: &Sender<WorkerCmd>) {
    let Some(intent) = app.write.intent().cloned() else {
        return;
    };
    // The first gate: a read-only session closes the confirmation and sends
    // nothing. The worker holds the same rule for any path that misses this one.
    if !app.allow_write {
        app.cancel_confirm();
        app.note(worker::WRITES_OFF);
        return;
    }
    match intent.clone() {
        WriteIntent::ApplyBands { .. } if app.undo_staged.is_some() => {
            // The staged revert, exactly as the review showed it.
            if let Some(payload) = app.undo_staged.take() {
                let _ = tx.send(WorkerCmd::ApplyBands {
                    payload,
                    intent: intent.clone(),
                    force: true,
                });
            }
        }
        WriteIntent::ApplyBands { .. } => {
            let Some(snap) = &app.snap else { return };
            let payload = bands::resolve(
                &app.band_mode,
                &app.bands_selected,
                snap.all_bands_mask.as_deref(),
                snap.network_bands_mask
                    .as_deref()
                    .or(snap.all_bands_mask.as_deref()),
                Some(app.band_option.as_str()),
            );
            let _ = tx.send(WorkerCmd::ApplyBands {
                payload,
                intent: intent.clone(),
                force: false,
            });
        }
        WriteIntent::SetDns { primary, secondary } => {
            let _ = tx.send(WorkerCmd::ApplyDns {
                primary,
                secondary,
                reset: false,
                intent: intent.clone(),
            });
        }
        WriteIntent::ResetDns => {
            let _ = tx.send(WorkerCmd::ApplyDns {
                primary: String::new(),
                secondary: String::new(),
                reset: true,
                intent: intent.clone(),
            });
        }
        WriteIntent::RenewIp => {
            let _ = tx.send(WorkerCmd::Renew {
                intent: intent.clone(),
            });
        }
        WriteIntent::SetWifi { index, on, .. } => {
            let _ = tx.send(WorkerCmd::ApplyWifi {
                index,
                on,
                intent: intent.clone(),
            });
        }
    }
    app.settle_write(WriteState::Pending {
        intent,
        since: std::time::Instant::now(),
    });
}

fn print_human(s: &Snapshot) {
    let sig = &s.signal;
    println!(
        "router   {}  ({} / {})",
        s.router,
        s.device.name.as_deref().unwrap_or("?"),
        s.device.software.as_deref().unwrap_or("?")
    );
    println!(
        "network  {} · {} · ENDC {} · bars {}/{}",
        s.plmn.name,
        s.connection.net_type,
        if s.connection.endc { "on" } else { "off" },
        s.connection.signal_bars,
        s.connection.nr_bars
    );
    println!(
        "signal   RSRP {} · RSRQ {} · SINR {} · RSSI {}",
        opt(sig.rsrp_dbm, "dBm"),
        opt(sig.rsrq_db, "dB"),
        opt(sig.sinr_db, "dB"),
        opt(sig.rssi_dbm, "dBm")
    );
    println!(
        "cell     {} · {} · PCI {} · EARFCN {} · {}",
        sig.band.as_deref().unwrap_or("-"),
        match (sig.dl_mhz, sig.ul_mhz) {
            (Some(d), Some(u)) => format!("{d}/{u} MHz"),
            _ => "-".to_string(),
        },
        sig.pci.map(|v| v.to_string()).unwrap_or_else(|| "-".into()),
        sig.earfcn.as_deref().unwrap_or("-"),
        sig.tm.as_deref().unwrap_or("-")
    );
    println!(
        "speed    down {} · up {}",
        speed_text(s.traffic.dl_rate_bytes, s.traffic.dl_rate_missing),
        speed_text(s.traffic.ul_rate_bytes, s.traffic.ul_rate_missing)
    );
    println!(
        "usage    session {} down / {} up · total {} down",
        if s.traffic.session_missing {
            "n/a".into()
        } else {
            human_bytes(s.traffic.session_dl_bytes)
        },
        if s.traffic.session_missing {
            "n/a".into()
        } else {
            human_bytes(s.traffic.session_ul_bytes)
        },
        if s.traffic.totals_missing {
            "n/a".into()
        } else {
            human_bytes(s.traffic.total_dl_bytes)
        }
    );
    println!("clients  {}", s.wifi_count_text());
    for c in &s.clients {
        println!(
            "         {:<28} {:<15} {} {}",
            c.name.as_deref().unwrap_or("(unnamed)"),
            c.ip.as_deref().unwrap_or("-"),
            c.mac.as_deref().unwrap_or("-"),
            c.freq.as_deref().unwrap_or("")
        );
    }
    if let Some(nr) = sig.nr.as_ref().filter(|n| n.has_figure()) {
        println!(
            "5g       RSRP {} · SINR {} · {}",
            opt(nr.rsrp_dbm, "dBm"),
            opt(nr.sinr_db, "dB"),
            nr.band.as_deref().unwrap_or("-")
        );
    } else if sig.nr.is_some() {
        println!("5g       no NR figure in this read");
    } else {
        println!("5g       not exposed by this firmware");
    }
}

fn opt<T: std::fmt::Display>(v: Option<T>, unit: &str) -> String {
    v.map(|x| format!("{x} {unit}"))
        .unwrap_or_else(|| "-".into())
}

/// A rate in bytes per second for the plain status print, `n/a` when the read
/// carried none.
fn speed_text(bytes: u64, missing: bool) -> String {
    if missing {
        "n/a".into()
    } else {
        format!("{}/s", human_bytes(bytes))
    }
}

fn human_bytes(v: u64) -> String {
    const K: f64 = 1024.0;
    let f = v as f64;
    if f >= K * K * K * K {
        format!("{:.2} TB", f / (K * K * K * K))
    } else if f >= K * K * K {
        format!("{:.2} GB", f / (K * K * K))
    } else if f >= K * K {
        format!("{:.1} MB", f / (K * K))
    } else if f >= K {
        format!("{:.0} KB", f / K)
    } else {
        format!("{v} B")
    }
}

/// How long the link is given to hold an address before a measurement starts:
/// the address comes back before the route and DNS behind it settle.
const LINK_GRACE: Duration = Duration::from_secs(5);

/// Set by the SIGINT handler and read by the loop. A signal handler may only
/// touch an atomic: everything else (the restore, the exit code) happens on the
/// normal path the flag sends the loop down.
static INTERRUPTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

extern "C" fn on_sigint(_sig: libc::c_int) {
    INTERRUPTED.store(true, std::sync::atomic::Ordering::SeqCst);
}

/// "1,3,5": the spelling the table and the restore hint use.
fn label_of(bands: &[u8]) -> String {
    bands
        .iter()
        .map(u8::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

/// The interface this host would send a packet to `target` through, read from
/// the kernel's own routing answer.
fn route_dev(target: &str) -> Option<String> {
    let out = std::process::Command::new("ip")
        .args(["route", "get", target])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    text.split_whitespace()
        .skip_while(|w| *w != "dev")
        .nth(1)
        .map(str::to_string)
}

/// The table T3.4 describes: measured rows first, then the ones that carry no
/// number, in the order they were tried.
fn print_scan_table(rows: &[routwatch::scan::SetResult]) {
    println!("radius: this measures this host's path through the router, not the WAN link alone");
    println!(
        "{:<12} {:<27} {:>11} {:>11} {:>8} note",
        "set", "result", "down", "up", "ttfb"
    );
    for i in routwatch::scan::rank(rows) {
        let r = &rows[i];
        let (down, up, ttfb) = match &r.outcome {
            routwatch::scan::Outcome::Measured {
                down_bps,
                up_bps,
                ttfb_ms,
            } => (
                ui::widgets::bitrate(*down_bps),
                up_bps
                    .map(ui::widgets::bitrate)
                    .unwrap_or_else(|| "-".into()),
                format!("{ttfb_ms:.0} ms"),
            ),
            _ => ("-".into(), "-".into(), "-".into()),
        };
        let note = r
            .note
            .clone()
            .or_else(|| r.outcome.why().map(str::to_string))
            .unwrap_or_default();
        println!(
            "{:<12} {:<27} {:>11} {:>11} {:>8} {}",
            label_of(&r.bands),
            r.outcome.label(),
            down,
            up,
            ttfb,
            note
        );
    }
}

/// The real `ScanIo`: one router client, one speed-test plan, one SIGINT flag.
struct LiveScan<'a> {
    client: &'a mut HuaweiClient,
    plan: &'a routwatch::config::Speedtest,
    mode_code: String,
    option: Option<String>,
    lte_all: Option<String>,
    network_all: Option<String>,
    settle: Duration,
    start: routwatch::model::NetMode,
    start_bands: Vec<u8>,
    last_bands: Option<Vec<u8>>,
    wrote: bool,
    save: bool,
    radio: routwatch::history::Radio,
    interrupted: &'a std::sync::atomic::AtomicBool,
}

impl LiveScan<'_> {
    /// The payload for a set, built against the device's own masks so the
    /// router is never handed a constant this firmware did not report.
    fn payload(&self, bands: &[u8]) -> bands::BandPayload {
        bands::resolve(
            &self.mode_code,
            bands,
            self.lte_all.as_deref(),
            self.network_all.as_deref(),
            self.option.as_deref(),
        )
    }

    fn write(
        &mut self,
        payload: &bands::BandPayload,
        bands: &[u8],
        force: bool,
    ) -> Result<(), String> {
        let intent = WriteIntent::ApplyBands {
            mode: payload.network_mode.clone(),
            bands: bands.to_vec(),
            mask: payload.lte_band.clone(),
            option: payload.network_option.clone(),
        };
        match write::apply_bands(self.client, payload, intent, force, &mut |_| {}) {
            WriteState::Success { .. } => Ok(()),
            other => Err(other.label()),
        }
    }
}

impl routwatch::scan::ScanIo for LiveScan<'_> {
    fn apply(&mut self, bands: &[u8]) -> Result<(), String> {
        let payload = self.payload(bands);
        let out = self.write(&payload, bands, false);
        if out.is_ok() {
            self.wrote = true;
            self.last_bands = Some(bands.to_vec());
        }
        out
    }

    fn settle(&mut self) -> routwatch::scan::Settle {
        let limits = write::VerifyLimits {
            reread: write::VERIFY_REREAD,
            window: self.settle,
        };
        let (hit, _, _) = write::poll_with(
            || parse::wan_addr(self.client),
            |ip: &Option<String>| ip.is_some(),
            limits,
            std::thread::sleep,
        );
        if self.interrupted.load(std::sync::atomic::Ordering::SeqCst) {
            return routwatch::scan::Settle::Interrupted;
        }
        match hit {
            Some(_) => {
                std::thread::sleep(LINK_GRACE);
                routwatch::scan::Settle::Ready
            }
            None => routwatch::scan::Settle::NoService,
        }
    }

    fn measure(&mut self) -> Result<routwatch::scan::Outcome, String> {
        let started = std::time::Instant::now();
        let r = routwatch::speedtest::run(self.plan, self.interrupted, |_| {})?;
        if self.save {
            if let Some(path) = routwatch::history::path() {
                let mut radio = self.radio.clone();
                radio.band = self.last_bands.as_deref().map(label_of);
                let entry = routwatch::history::Entry::from_result(
                    &r,
                    self.plan,
                    routwatch::history::Source::Cli,
                    Some(&radio),
                    routwatch::history::Pings::default(),
                    started.elapsed().as_millis() as u64,
                    routwatch::app::unix_now(),
                );
                if let Err(e) = routwatch::history::append(&path, &entry) {
                    eprintln!("speed run not saved: {e}");
                }
            }
        }
        Ok(routwatch::scan::Outcome::Measured {
            down_bps: r.download_bps,
            up_bps: (r.upload_bps > 0.0).then_some(r.upload_bps),
            ttfb_ms: r.ttfb_ms,
        })
    }

    fn applied(&self) -> bool {
        self.wrote
    }

    fn restore(&mut self) -> Result<(), String> {
        // `force` because the radio may already be back on the starting mask by
        // itself after the last set failed: the user asked for that mask, so the
        // write proves it rather than trusting a read.
        let payload = bands::BandPayload {
            network_mode: self
                .start
                .network_mode
                .clone()
                .unwrap_or_else(|| "00".to_string()),
            network_band: self
                .start
                .network_band
                .clone()
                .unwrap_or_else(|| self.start.lte_band.clone().unwrap_or_default()),
            lte_band: self
                .start
                .lte_band
                .clone()
                .unwrap_or_else(|| "0".to_string()),
            network_option: self.start.network_option.clone(),
        };
        let bands_now = self.start_bands.clone();
        self.write(&payload, &bands_now, true)
    }

    fn interrupted(&self) -> bool {
        self.interrupted.load(std::sync::atomic::Ordering::SeqCst)
    }
}

#[cfg(test)]
mod key_tests {
    use super::handle_key;
    use super::normalise_key;
    use super::RestoreOnDrop;
    use super::WorkerCmd;
    use super::TAB_HELP;
    use ratatui::crossterm::event::KeyCode;
    use ratatui::crossterm::event::{KeyEvent, KeyModifiers};
    use routwatch::app::{App, Tab, View};
    use routwatch::ui::tab_from_key;
    use std::sync::atomic::Ordering;
    use std::sync::mpsc::channel;

    /// A Correlation app with 300 replies, a no-reply burst and a spike, in
    /// replay at the end of the stream.
    fn correlation_app() -> App {
        use routwatch::network::{
            MeasurePhase, MeasureSource, NetworkSample, ProbeKind, ProbeOutcome, ProbeRunId,
        };
        let mut app = bare_app();
        app.tab = Tab::Network;
        app.net.classic = false;
        app.net.preview = true;
        app.net.target("192.0.2.10").unwrap();
        let target = app.net.key().unwrap().target.clone();
        let t0 = 1_800_000_000_000u64;
        for i in 1..=300u32 {
            let (o, rtt) = match i {
                90..=94 => (ProbeOutcome::NoReply, None),
                150 => (ProbeOutcome::Success, Some(140.0)),
                _ => (ProbeOutcome::Success, Some(18.0 + f64::from(i % 17) * 0.7)),
            };
            app.net.ingest(NetworkSample::new(
                ProbeRunId(1),
                i,
                target.clone(),
                None,
                ProbeKind::Icmp,
                MeasureSource::Replay,
                MeasurePhase::Standalone,
                t0 + u64::from(i) * 1_000,
                0,
                o,
                rtt,
            ));
        }
        app.net.replay = Some(t0 + 301_000);
        app.net.page = (0..routwatch::network::view::PAGES.len())
            .find(|&i| {
                routwatch::network::view::NetworkPage::page_at(i)
                    == Some(routwatch::network::view::NetworkPage::Correlation)
            })
            .unwrap();
        app
    }

    /// Every event key leaves the chosen event inside the drawn
    /// window, through the real handler, and End returns to the newest data.
    #[test]
    fn selecting_an_event_moves_the_window_onto_it() {
        let (tx, _rx) = channel();
        let mut app = correlation_app();
        let stale = app.refresh_ms.max(2000).saturating_mul(3);
        let total = app.net.marks(stale).len();
        assert!(total > 1, "the stream carries several events");
        let inside = |app: &App| {
            let k = app.net.event.expect("an event is selected");
            let at = app.net.marks(stale)[k].at_ms;
            let (lo, hi) = app.net.bounds();
            assert!(
                (lo..=hi).contains(&at),
                "event {k} at {at} outside {lo}..={hi}"
            );
            let clock = routwatch::signal_history::local_clock_ms(at);
            let text = routwatch::ui::render_to_string(app, 160, 45);
            assert!(text.contains(&clock), "the frame never shows {clock}");
            k
        };
        handle_key(&mut app, key(KeyCode::PageDown), &tx);
        assert_eq!(inside(&app), total - 1, "the first press picks the newest");
        for _ in 0..total + 1 {
            handle_key(&mut app, key(KeyCode::PageUp), &tx);
            inside(&app);
        }
        assert_eq!(app.net.event, Some(0), "the oldest is a floor, not a wrap");
        handle_key(&mut app, key(KeyCode::Char('>')), &tx);
        assert_eq!(inside(&app), 1);
        handle_key(&mut app, key(KeyCode::Char('<')), &tx);
        assert_eq!(inside(&app), 0);
        for _ in 0..total + 1 {
            handle_key(&mut app, key(KeyCode::Char('>')), &tx);
        }
        assert_eq!(inside(&app), total - 1, "the newest is a ceiling");
        handle_key(&mut app, key(KeyCode::End), &tx);
        assert_eq!(app.net.event, None, "End leaves the selection");
    }

    /// T15: the advertised Network keys reach every workspace through the
    /// real handler, with SHIFT where a terminal sends it, and End and the
    /// page keys land where the help says.
    #[test]
    fn network_keys_reach_every_workspace() {
        use routwatch::network::view::TopoView;
        let (tx, _rx) = channel();
        let mut app = correlation_app();
        app.net.page = 0;
        let draw = |app: &App, w, h| routwatch::ui::render_to_string(app, w, h);
        let shift = |c: char| KeyEvent::new(KeyCode::Char(c), KeyModifiers::SHIFT);
        let titles = [
            "RTT P50",
            "LATENCY",
            "MEASUREMENT",
            "Topology [MAP]",
            "EVENTS",
            "TARGETS",
        ];
        for (page, want) in titles.iter().enumerate() {
            assert_eq!(app.net.page, page);
            let text = draw(&app, 160, 45);
            assert!(text.contains(want), "page {page} lacks {want}\n{text}");
            handle_key(&mut app, key(KeyCode::Right), &tx);
        }
        // Topology: z walks MAP, HOST, PATH; `>` with SHIFT moves the segment.
        app.net.page = 3;
        handle_key(&mut app, key(KeyCode::Char('z')), &tx);
        assert_eq!(app.net.topo.view, TopoView::Host);
        handle_key(&mut app, shift('Z'), &tx);
        assert_eq!(app.net.topo.view, TopoView::Path, "case is normalised");
        handle_key(&mut app, shift('>'), &tx);
        assert_eq!(app.net.topo.segment, 1);
        assert!(draw(&app, 160, 45).contains("SEGMENT 2 EVIDENCE"));
        handle_key(&mut app, shift('<'), &tx);
        assert_eq!(app.net.topo.segment, 0);
        // A preview never runs tracepath; the page says so.
        handle_key(&mut app, key(KeyCode::Char('g')), &tx);
        assert!(app.net.topo.tracing.is_none());
        // Diagnostics: `a` swaps activity and attempts where both do not fit.
        app.net.page = 5;
        assert!(!draw(&app, 80, 24).contains("ATTEMPTS · newest first"));
        handle_key(&mut app, key(KeyCode::Char('a')), &tx);
        assert!(draw(&app, 80, 24).contains("ATTEMPTS · newest first"));
        // Speed & Quality: `<` opens the interval inspector only with a run.
        app.net.page = 2;
        handle_key(&mut app, shift('<'), &tx);
        assert_eq!(app.net.speed_inspect, None, "no run, no inspector");
        // Correlation: `f` cycles the filter, End leaves the selection.
        app.net.page = 4;
        let before = app.net.filter;
        handle_key(&mut app, key(KeyCode::Char('f')), &tx);
        assert_ne!(app.net.filter, before);
        for _ in 0..8 {
            if app.net.filter == before {
                break;
            }
            handle_key(&mut app, key(KeyCode::Char('f')), &tx);
        }
        assert_eq!(app.net.filter, before, "the filter cycle comes back");
        handle_key(&mut app, shift('>'), &tx);
        assert!(app.net.event.is_some());
        handle_key(&mut app, key(KeyCode::End), &tx);
        assert_eq!(app.net.event, None);
        // The sub-pages wrap both ways.
        app.net.page = 0;
        handle_key(&mut app, key(KeyCode::Left), &tx);
        assert_eq!(app.net.page, 5);
        handle_key(&mut app, key(KeyCode::Right), &tx);
        assert_eq!(app.net.page, 0);
    }

    /// D4: the event list counts the events of the window it draws, and the
    /// keys walk the list the page draws.
    #[test]
    fn event_keys_walk_the_drawn_list() {
        let (tx, _rx) = channel();
        let mut app = correlation_app();
        let stale = app.refresh_ms.max(2000).saturating_mul(3);
        for _ in 0..3 {
            handle_key(&mut app, key(KeyCode::PageUp), &tx);
            let k = app.net.event.unwrap();
            let drawn = app.net.marks_in_window(stale);
            assert!(
                drawn.iter().any(|(i, _)| *i == k),
                "selection {k} not drawn"
            );
            let text = routwatch::ui::render_to_string(&app, 160, 45);
            let title = format!("{} in window", drawn.len());
            assert!(text.contains(&title), "title lacks {title}");
            assert!(!text.contains("No events in window"));
        }
    }

    /// The handler is the only place a digit is turned into a tab: if the arm
    /// stops at '9', the bar can print `0 Align` while the key does nothing.
    #[test]
    fn the_tenth_tab_key_selects_the_tenth_tab() {
        let (tx, _rx) = channel();
        let mut app = bare_app();
        assert_eq!(app.tab, Tab::Dashboard);
        handle_key(&mut app, key(KeyCode::Char('0')), &tx);
        assert_eq!(app.tab, Tab::Align, "0 must reach the tenth tab");
        handle_key(&mut app, key(KeyCode::Char('1')), &tx);
        assert_eq!(
            app.tab,
            Tab::Dashboard,
            "and the digits still read in order"
        );
    }

    #[test]
    fn the_feed_key_owns_j_k_space_and_esc_only_while_it_is_open() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut app = App::new(
            routwatch::theme::by_name("dark"),
            routwatch::theme::GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        for i in 0..3 {
            app.log(routwatch::app::LogLevel::Info, format!("line {i}"));
        }

        // `i` opens the feed and starts following.
        handle_key(&mut app, key(KeyCode::Char('i')), &tx);
        assert!(app.events_open, "i must open the feed");
        assert!(!app.events_paused);

        // `j` moves inside the feed instead of moving a client selection.
        handle_key(&mut app, key(KeyCode::Char('j')), &tx);
        assert_eq!(app.event_cursor(), Some(1));
        assert!(app.events_paused, "moving pauses");
        let clients_before = app.client_sel;
        handle_key(&mut app, key(KeyCode::Char('j')), &tx);
        assert_ne!(app.event_cursor(), Some(1), "j did not move the feed");
        assert_eq!(app.client_sel, clients_before, "j leaked to the clients");

        // space pauses and resumes; resuming returns to the newest line.
        handle_key(&mut app, key(KeyCode::Char(' ')), &tx);
        assert!(!app.events_paused);
        assert_eq!(app.event_cursor(), Some(0));

        // digits still reach a section while the feed is open.
        handle_key(&mut app, key(KeyCode::Char('3')), &tx);
        assert_eq!(app.tab, Tab::Traffic);

        // Esc closes the feed, not the help panel.
        handle_key(&mut app, key(KeyCode::Esc), &tx);
        assert!(!app.events_open);
    }

    /// The scale key answers on the Align tab and nowhere else, and it says which
    /// scale the strip is now drawn against so the reader is not left guessing why
    /// the ink changed height.
    #[test]
    fn the_scale_key_flips_the_strip() {
        let (tx, _rx) = channel();
        let mut app = bare_app();
        app.tab = Tab::Traffic;
        handle_key(&mut app, key(KeyCode::Char('h')), &tx);
        assert!(
            !app.align_scale_absolute,
            "the key belongs to the Align tab"
        );

        app.tab = Tab::Align;
        handle_key(&mut app, key(KeyCode::Char('h')), &tx);
        assert!(app.align_scale_absolute, "the key flips the scale");
        let said = |app: &App| app.notice.as_ref().map(|(msg, _)| msg.clone());
        let msg = said(&app).expect("the flip is said in words");
        assert!(
            msg.contains("strip scale") && msg.contains("SINR range"),
            "{msg}"
        );
        handle_key(&mut app, key(KeyCode::Char('h')), &tx);
        assert!(!app.align_scale_absolute, "the same key flips it back");
        let msg = said(&app).expect("the flip back is said too");
        assert!(msg.contains("the window's own reads"), "{msg}");
        // The row is in the help, under a heading of its own.
        let rows = routwatch::ui::help::rows();
        let at = rows
            .iter()
            .position(|r| matches!(r, routwatch::ui::help::HelpRow::Key(k) if k.keys == "h"))
            .expect("the scale row");
        let heading = rows[..at]
            .iter()
            .rev()
            .find_map(|r| match r {
                routwatch::ui::help::HelpRow::Heading(h) => Some(*h),
                _ => None,
            })
            .expect("a heading above the row");
        assert_eq!(heading, "ALIGN (Tab 0)", "the row sits under its section");
    }

    /// Enter inside the feed opens the entry the cursor is on, and the same key
    /// closes it again: the detail box is a layer over the feed, so one press
    /// never drops the reader back to the tab.
    #[test]
    fn enter_opens_the_detail_of_the_selected_entry() {
        let (tx, _rx) = channel();
        let mut app = bare_app();
        for i in 0..3 {
            app.log(routwatch::app::LogLevel::Info, format!("line {i}"));
        }
        handle_key(&mut app, key(KeyCode::Char('i')), &tx);
        assert!(!app.detail_open, "the feed opens on the list");
        handle_key(&mut app, key(KeyCode::Char('j')), &tx);
        assert_eq!(app.event_cursor(), Some(1));

        handle_key(&mut app, key(KeyCode::Enter), &tx);
        assert!(app.detail_open, "Enter opened the entry");
        assert_eq!(app.event_cursor(), Some(1), "on the selected entry");

        // Esc closes the box and leaves the feed open; a second Esc closes the
        // feed.
        handle_key(&mut app, key(KeyCode::Esc), &tx);
        assert!(!app.detail_open);
        assert!(app.events_open, "Esc did not fall through to the tab");
        handle_key(&mut app, key(KeyCode::Esc), &tx);
        assert!(!app.events_open);

        // Reopening the feed starts on the list again.
        handle_key(&mut app, key(KeyCode::Char('i')), &tx);
        assert!(!app.detail_open);
    }

    /// A write that settles while the feed is open draws its result over the
    /// feed, so the result takes the keys first: one key dismisses it, and the
    /// feed answers again from the next one. Neither window is left stuck.
    #[test]
    fn a_settled_write_over_the_feed_answers_first_then_the_feed() {
        let (tx, _rx) = channel();
        let mut app = bare_app();
        for i in 0..3 {
            app.log(routwatch::app::LogLevel::Info, format!("line {i}"));
        }
        handle_key(&mut app, key(KeyCode::Char('i')), &tx);
        assert!(app.events_open, "i opens the feed");
        app.settle_write(WriteState::Failed {
            intent: WriteIntent::ResetDns,
            err: "error 100006".into(),
        });
        assert!(app.write.is_settled(), "the banner is up");

        // space dismisses the result on top; the feed under it is untouched.
        handle_key(&mut app, key(KeyCode::Char(' ')), &tx);
        assert!(!app.write.is_settled(), "space dismissed the banner");
        assert!(!app.events_paused, "space did not reach the feed under it");
        assert!(app.events_open, "the feed is still open");

        // The feed has the keys back: space pauses it, Esc closes it.
        handle_key(&mut app, key(KeyCode::Char(' ')), &tx);
        assert!(app.events_paused, "space reached the feed");
        handle_key(&mut app, key(KeyCode::Esc), &tx);
        assert!(!app.events_open, "Esc closed the feed");
    }

    /// `?` opens This page in the full view; `←` steps back to All keys.
    fn open_all_keys(app: &mut App, tx: &std::sync::mpsc::Sender<WorkerCmd>) {
        handle_key(app, key(KeyCode::Char('?')), tx);
        assert_eq!(app.help_part, routwatch::app::HelpPart::Page);
        handle_key(app, key(KeyCode::Left), tx);
        assert_eq!(app.help_part, routwatch::app::HelpPart::Keys);
    }

    /// Outside the full view and in a replay `?` opens All keys and says what
    /// works there; This page is not offered, so `←` and `→` step between
    /// Metrics and All keys. In the full view `?` opens This page.
    #[test]
    fn help_opens_on_all_keys_outside_the_full_view() {
        use routwatch::app::HelpPart;
        let (tx, _rx) = channel();
        for view in [View::Gauges, View::Lite, View::Dense] {
            let mut app = bare_app();
            app.view = view;
            handle_key(&mut app, key(KeyCode::Char('?')), &tx);
            assert_eq!(app.help_part, HelpPart::Keys, "{view:?}");
            let frame = routwatch::ui::render_to_string(&app, 100, 30);
            assert!(
                frame.contains(&format!("{} view: only GLOBAL KEYS work here", view.name())),
                "{view:?}\n{frame}"
            );
            assert!(!frame.contains("This page"), "{view:?}\n{frame}");
            handle_key(&mut app, key(KeyCode::Right), &tx);
            assert_eq!(app.help_part, HelpPart::Metrics, "{view:?}");
            handle_key(&mut app, key(KeyCode::Right), &tx);
            assert_eq!(app.help_part, HelpPart::Keys, "{view:?}: → wraps");
        }
        let mut app = bare_app();
        app.net.replay = Some(Default::default());
        assert_eq!(
            super::replay_key(&mut app, key(KeyCode::Char('?'))),
            super::ReplayKey::Draw
        );
        assert!(app.help);
        assert_eq!(app.help_part, HelpPart::Keys);
        let frame = routwatch::ui::render_to_string(&app, 100, 30);
        assert!(
            frame.contains("a replay answers only the keys below"),
            "{frame}"
        );
        super::replay_key(&mut app, key(KeyCode::Left));
        assert_eq!(app.help_part, HelpPart::Metrics, "← in a replay");
        let mut app = bare_app();
        handle_key(&mut app, key(KeyCode::Char('?')), &tx);
        assert_eq!(
            app.help_part,
            HelpPart::Page,
            "the full view opens This page"
        );
    }

    /// `←` and `→` step through the offered sections and wrap: This page,
    /// Metrics, All keys in the full view; Metrics and All keys outside it and
    /// in a replay. A tab switch keeps Metrics and its entry.
    #[test]
    fn the_section_keys_cycle_everywhere() {
        use routwatch::app::HelpPart::{Keys, Metrics, Page};
        let (tx, _rx) = channel();
        let mut app = bare_app();
        handle_key(&mut app, key(KeyCode::Char('?')), &tx);
        for want in [Metrics, Keys, Page] {
            handle_key(&mut app, key(KeyCode::Right), &tx);
            assert_eq!(app.help_part, want);
        }
        for want in [Keys, Metrics, Page] {
            handle_key(&mut app, key(KeyCode::Left), &tx);
            assert_eq!(app.help_part, want);
        }
        handle_key(&mut app, key(KeyCode::Right), &tx);
        handle_key(&mut app, key(KeyCode::Char('j')), &tx);
        let entry = app.help_off;
        handle_key(&mut app, key(KeyCode::Char('3')), &tx);
        assert_eq!(
            (app.help_part, app.help_off),
            (Metrics, entry),
            "a tab switch"
        );
        let mut app = bare_app();
        app.view = View::Gauges;
        handle_key(&mut app, key(KeyCode::Char('?')), &tx);
        for want in [Metrics, Keys, Metrics] {
            handle_key(&mut app, key(KeyCode::Right), &tx);
            assert_eq!(app.help_part, want, "Gauges");
        }
        let mut app = bare_app();
        app.net.replay = Some(Default::default());
        super::replay_key(&mut app, key(KeyCode::Char('?')));
        for want in [Metrics, Keys] {
            super::replay_key(&mut app, key(KeyCode::Right));
            assert_eq!(app.help_part, want, "replay");
        }
    }

    /// `Enter` on a number of This page opens its entry in Metrics, and on a
    /// sign Metrics explains opens that state; on any other row it does
    /// nothing.
    #[test]
    fn enter_on_a_number_opens_its_metric() {
        use routwatch::app::HelpPart;
        use routwatch::help_metrics::MetricId;
        let (tx, _rx) = channel();
        let mut app = bare_app();
        app.select_tab(routwatch::app::Tab::Signal);
        handle_key(&mut app, key(KeyCode::Char('?')), &tx);
        assert_eq!(app.help_part, HelpPart::Page);
        let start = app.help_off;
        handle_key(&mut app, key(KeyCode::Enter), &tx);
        assert_eq!(
            (app.help_part, app.help_off),
            (HelpPart::Page, start),
            "Enter on a key row"
        );
        while routwatch::ui::help::selected_metric(&app).is_none() {
            let at = app.help_off;
            handle_key(&mut app, key(KeyCode::Char('j')), &tx);
            assert_ne!(app.help_off, at, "Signal's This page lists a number");
        }
        let id = routwatch::ui::help::selected_metric(&app).expect("a number");
        assert_eq!(id, MetricId::Sinr);
        handle_key(&mut app, key(KeyCode::Enter), &tx);
        assert_eq!(app.help_part, HelpPart::Metrics);
        assert_eq!(app.help_off, routwatch::ui::help::metric_row(id));
        let frame = routwatch::ui::render_to_string(&app, 120, 40);
        assert!(frame.contains("SINR · dB"), "{frame}");
        // A sign with a STATES entry: Overview's `-`.
        let mut app = bare_app();
        app.select_tab(routwatch::app::Tab::Network);
        app.net.classic = false;
        app.net.page = 0;
        handle_key(&mut app, key(KeyCode::Char('?')), &tx);
        while routwatch::ui::help::selected_metric(&app) != Some(MetricId::Missing) {
            let at = app.help_off;
            handle_key(&mut app, key(KeyCode::Char('j')), &tx);
            assert_ne!(app.help_off, at, "Overview's This page shows the sign -");
        }
        handle_key(&mut app, key(KeyCode::Enter), &tx);
        assert_eq!(app.help_part, HelpPart::Metrics);
        assert_eq!(
            app.help_off,
            routwatch::ui::help::metric_row(MetricId::Missing)
        );
    }

    /// Type into the open help's search.
    fn search_for(app: &mut App, text: &str, tx: &std::sync::mpsc::Sender<WorkerCmd>) {
        handle_key(app, key(KeyCode::Char('/')), tx);
        assert!(routwatch::keys::help_searching(app));
        for c in text.chars() {
            handle_key(app, key(KeyCode::Char(c)), tx);
        }
    }

    /// The search finds keys, metrics, states and steps, any case, and each
    /// result names its section; Enter opens the result where it lives.
    #[test]
    fn search_finds_keys_metrics_states_and_steps() {
        use routwatch::app::HelpPart;
        let (tx, _rx) = channel();
        let mut app = bare_app();
        app.select_tab(routwatch::app::Tab::Network);
        app.net.classic = false;
        app.net.page = 1;
        handle_key(&mut app, key(KeyCode::Char('?')), &tx);
        for (query, part, name) in [
            ("SINR", HelpPart::Metrics, "SINR"),
            ("dropped on this", HelpPart::Metrics, "not delivered"),
            ("tries tcp port", HelpPart::Page, "timeout"),
            ("time it beside", HelpPart::Page, "8 m"),
            ("radio details", HelpPart::Keys, "d"),
        ] {
            search_for(&mut app, query, &tx);
            let hits = routwatch::ui::help::help_hits(&app, query);
            let at = hits
                .iter()
                .position(|h| h.part == part && h.name == name)
                .unwrap_or_else(|| panic!("{query}: {hits:#?}"));
            let frame = routwatch::ui::render_to_string(&app, 120, 40);
            assert!(frame.contains(hits[0].section()), "{query}\n{frame}");
            for _ in 0..at {
                handle_key(&mut app, key(KeyCode::Down), &tx);
            }
            handle_key(&mut app, key(KeyCode::Enter), &tx);
            assert!(app.input.is_none(), "{query}: Enter closes the field");
            assert_eq!(app.help_part, part, "{query}");
            assert_eq!(app.help_off, hits[at].row, "{query}");
        }
    }

    /// Every letter goes to the field, q, ? and the digits included, live and
    /// in a replay; Ctrl+C still quits. `/` on Clients keeps its own search.
    #[test]
    fn search_takes_every_letter() {
        let (tx, _rx) = channel();
        let mut app = bare_app();
        handle_key(&mut app, key(KeyCode::Char('?')), &tx);
        search_for(&mut app, "q?3/j", &tx);
        assert!(!app.quit && app.help);
        assert_eq!(app.input.as_ref().map(|i| i.value.as_str()), Some("q?3/j"));
        let mut replay = bare_app();
        replay.net.replay = Some(Default::default());
        super::replay_key(&mut replay, key(KeyCode::Char('?')));
        super::replay_key(&mut replay, key(KeyCode::Char('/')));
        for c in "q.? ".chars() {
            assert_eq!(
                super::replay_key(&mut replay, key(KeyCode::Char(c))),
                super::ReplayKey::Draw,
                "{c:?} in a replay search"
            );
        }
        assert_eq!(
            replay.input.as_ref().map(|i| i.value.as_str()),
            Some("q.? ")
        );
        assert!(
            !replay.replay_paused,
            "space typed, the replay did not pause"
        );
        handle_key(
            &mut app,
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
            &tx,
        );
        assert!(app.quit, "Ctrl+C quits from the search");
        let mut clients = bare_app();
        clients.select_tab(routwatch::app::Tab::Clients);
        handle_key(&mut clients, key(KeyCode::Char('/')), &tx);
        assert_eq!(
            clients.input.as_ref().map(|i| i.kind),
            Some(routwatch::app::InputKind::ClientSearch)
        );
    }

    /// Esc returns to the section and row the search began on, and the text
    /// is gone with the field.
    #[test]
    fn search_esc_returns_to_the_row() {
        use routwatch::app::HelpPart;
        let (tx, _rx) = channel();
        let mut app = bare_app();
        handle_key(&mut app, key(KeyCode::Char('?')), &tx);
        handle_key(&mut app, key(KeyCode::Right), &tx);
        handle_key(&mut app, key(KeyCode::Char('j')), &tx);
        let (part, off) = (app.help_part, app.help_off);
        assert_eq!(part, HelpPart::Metrics);
        search_for(&mut app, "keys", &tx);
        handle_key(&mut app, key(KeyCode::Down), &tx);
        handle_key(&mut app, key(KeyCode::Esc), &tx);
        assert!(app.help && app.input.is_none());
        assert_eq!((app.help_part, app.help_off), (part, off));
        handle_key(&mut app, key(KeyCode::Char('/')), &tx);
        assert_eq!(app.input.as_ref().map(|i| i.value.as_str()), Some(""));
    }

    /// No result draws a line that says so, at every size, and Enter there
    /// keeps the field open.
    #[test]
    fn search_with_no_match_says_so() {
        let (tx, _rx) = channel();
        let mut app = bare_app();
        handle_key(&mut app, key(KeyCode::Char('?')), &tx);
        search_for(&mut app, "zzzq", &tx);
        for (w, h) in [(60u16, 12u16), (80, 24), (120, 40)] {
            let frame = routwatch::ui::render_to_string(&app, w, h);
            assert!(frame.contains("nothing matches zzzq"), "{w}x{h}\n{frame}");
            assert!(frame.contains("0 found"), "{w}x{h}\n{frame}");
        }
        handle_key(&mut app, key(KeyCode::Enter), &tx);
        assert!(routwatch::keys::help_searching(&app));
    }

    /// The `n`th key row after row `at` of the All keys list (headings are
    /// skipped), and where the list's last key row is.
    fn key_row_after(at: u16, n: usize) -> u16 {
        let rows = routwatch::ui::help::rows();
        let keys: Vec<u16> = rows
            .iter()
            .enumerate()
            .filter(|(_, r)| matches!(r, routwatch::ui::help::HelpRow::Key(_)))
            .map(|(i, _)| i as u16)
            .collect();
        let from = keys.iter().position(|k| *k >= at).unwrap_or(0);
        keys[(from + n).min(keys.len() - 1)]
    }

    /// The help's selection is a contract between the renderer and the keys:
    /// the renderer records how many rows one page shows, and the keys move the
    /// selection by that many, so `j` must not leak to the selection behind it.
    #[test]
    fn the_help_overlay_owns_j_and_k_while_it_is_open() {
        let (tx, _rx) = channel();
        let mut app = bare_app();
        app.client_sel = 2;
        app.dash_sel = 2;

        let base = routwatch::ui::help::section_row(Tab::Dashboard) + 1;
        open_all_keys(&mut app, &tx);
        assert!(app.help, "? must open the help");
        assert_eq!(
            app.help_off, base,
            "a fresh open lands on the tab's first key"
        );

        app.help_cap.set(10);
        handle_key(&mut app, key(KeyCode::Char('j')), &tx);
        assert_eq!(app.help_off, key_row_after(base, 1), "j must move the help");
        handle_key(&mut app, key(KeyCode::Down), &tx);
        assert_eq!(
            app.help_off,
            key_row_after(base, 2),
            "Down must move the help"
        );
        handle_key(&mut app, key(KeyCode::PageDown), &tx);
        assert_eq!(
            app.help_off,
            key_row_after(base, 12),
            "PgDn moves by the rows one page shows"
        );
        handle_key(&mut app, key(KeyCode::Char('k')), &tx);
        assert_eq!(app.help_off, key_row_after(base, 11));
        handle_key(&mut app, key(KeyCode::PageUp), &tx);
        assert_eq!(app.help_off, key_row_after(base, 1));
        assert_eq!(app.client_sel, 2, "j must not move the selection");
        assert_eq!(app.dash_sel, 2, "j must not move the dashboard cursor");

        // `?` closes it, and the next open lands on the current tab again,
        // wherever the last one was moved to.
        handle_key(&mut app, key(KeyCode::Char('?')), &tx);
        assert!(!app.help);
        open_all_keys(&mut app, &tx);
        assert!(app.help);
        assert_eq!(app.help_off, base);
        handle_key(&mut app, key(KeyCode::Esc), &tx);
        assert!(!app.help, "Esc must still close the help");

        // Every tab has a section, Signal included, and `?` opens on it.
        app.tab = Tab::Signal;
        open_all_keys(&mut app, &tx);
        assert_eq!(
            app.help_off,
            routwatch::ui::help::section_row(Tab::Signal) + 1
        );
    }

    /// `?` opens on the section of the tab in view, its heading at the top of
    /// the window, and a section in the last window still answers the first
    /// move key.
    #[test]
    fn the_help_opens_on_the_current_tab() {
        let (tx, _rx) = channel();
        let mut app = bare_app();
        app.tab = Tab::Bands;
        open_all_keys(&mut app, &tx);
        assert_eq!(
            app.help_off,
            routwatch::ui::help::section_row(Tab::Bands) + 1
        );
        let frame = routwatch::ui::render_to_string(&app, 80, 30);
        let first = frame.lines().nth(4).unwrap_or_default();
        assert!(
            first.starts_with(" BANDS "),
            "the section heads the window: {first}"
        );
        handle_key(&mut app, key(KeyCode::Char('?')), &tx);

        app.tab = Tab::Align;
        open_all_keys(&mut app, &tx);
        let last = key_row_after(0, usize::MAX / 2);
        app.help_off = last;
        let _ = routwatch::ui::render_to_string(&app, 100, 30);
        handle_key(&mut app, key(KeyCode::Char('k')), &tx);
        assert_eq!(app.help_off, prev_key_row(last), "k moves one key up");
    }

    /// The key row before row `at`.
    fn prev_key_row(at: u16) -> u16 {
        let rows = routwatch::ui::help::rows();
        (0..at)
            .rev()
            .find(|i| matches!(rows[*i as usize], routwatch::ui::help::HelpRow::Key(_)))
            .unwrap_or(at)
    }

    /// The selection stops on the last key row and on the first, so no key
    /// press is dead and the last section is reachable at any height.
    #[test]
    fn the_help_window_stops_on_the_last_row() {
        let (tx, _rx) = channel();
        let mut app = bare_app();
        let last = key_row_after(0, usize::MAX / 2);
        app.help_cap.set(16);
        open_all_keys(&mut app, &tx);

        for _ in 0..40 {
            handle_key(&mut app, key(KeyCode::PageDown), &tx);
        }
        assert_eq!(app.help_off, last, "the last page stops on the last row");
        handle_key(&mut app, key(KeyCode::Char('k')), &tx);
        assert_eq!(app.help_off, prev_key_row(last));

        for _ in 0..40 {
            handle_key(&mut app, key(KeyCode::PageUp), &tx);
        }
        assert_eq!(
            app.help_off,
            key_row_after(0, 0),
            "the top is the first key, not an underflow"
        );
    }

    /// The first frame leaves before the startup reads: the boot draw sits above
    /// the first `usage::load` in this file, so the screen answers at once and
    /// the disk work happens behind it. A reorder puts the disk back in front of
    /// the frame.
    #[test]
    fn the_first_frame_is_drawn_before_the_first_snapshot() {
        let src = include_str!("main.rs");
        let draw = src
            .find("terminal.draw(|f| ui::draw(f, &app))")
            .expect("the boot frame is drawn");
        let load = src
            .find("app.usage = routwatch::usage::load(&usage_path)")
            .expect("the startup ledger read");
        assert!(
            draw < load,
            "the first frame must be drawn before the startup reads"
        );
    }

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn shift_key(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c.to_ascii_uppercase()), KeyModifiers::SHIFT)
    }

    fn bare_app() -> App {
        let mut a = App::new(
            routwatch::theme::by_name("dark"),
            routwatch::theme::GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        a.net.isolate_probes();
        a
    }

    /// The key a footer hint names, from its first token.
    fn hinted_key(token: &str) -> Vec<KeyCode> {
        match token {
            "\u{2190}/\u{2192}" => vec![KeyCode::Left, KeyCode::Right],
            "\u{2191}/\u{2193}" => vec![KeyCode::Up, KeyCode::Down],
            "</>" => vec![KeyCode::Char('<'), KeyCode::Char('>')],
            "Space" => vec![KeyCode::Char(' ')],
            "Backspace" => vec![KeyCode::Backspace],
            "Enter" => vec![KeyCode::Enter],
            "End" => vec![KeyCode::End],
            "Esc" => vec![KeyCode::Esc],
            t if t.chars().count() == 3 && t.chars().nth(1) == Some('/') => {
                t.chars().filter(|c| *c != '/').map(KeyCode::Char).collect()
            }
            t if t.chars().count() == 1 => vec![KeyCode::Char(t.chars().next().unwrap())],
            _ => Vec::new(),
        }
    }

    /// The keys a footer names, read from the footer itself.
    fn footer_keys(app: &routwatch::app::App) -> Vec<(String, KeyCode)> {
        app.network_hints()
            .split(" \u{b7} ")
            .flat_map(|part| {
                let token = part.split_whitespace().next().unwrap_or("").to_string();
                hinted_key(&token)
                    .into_iter()
                    .map(move |k| (part.to_string(), k))
            })
            .collect()
    }

    /// T33: every key a Network footer names, on every page and Topology
    /// view, pressed through `handle_key`: it changes the rendered page or
    /// says why it cannot act here, and never reaches a global action (a
    /// run, a speed test, a worker command or a report export).
    #[test]
    fn advertised_keys_do_what_they_say() {
        use routwatch::network::view::TopoView;
        use routwatch::network::{
            MeasurePhase, MeasureSource, NetworkSample, ProbeKind, ProbeOutcome, ProbeRunId,
        };
        // Two targets with replies and a gap (an event for Correlation),
        // three saved tests and the intervals of a run: every footer key has
        // something to act on. Synthetic addresses only.
        let setup = |page: usize, view: TopoView| {
            let mut a = bare_app();
            a.select_tab(Tab::Network);
            a.net.classic = false;
            a.net.preview = true;
            // The targets answer far apart, so `n` changes what is drawn.
            for (host, base) in [("192.0.2.11", 20.0), ("192.0.2.10", 180.0)] {
                a.net.target(host).unwrap();
                let target = a.net.key().unwrap().target.clone();
                for i in (1..=20u32).chain(50..=70) {
                    a.net.ingest(NetworkSample::new(
                        ProbeRunId(7),
                        i,
                        target.clone(),
                        None,
                        ProbeKind::Icmp,
                        MeasureSource::Replay,
                        MeasurePhase::Standalone,
                        1_800_000_000_000 + u64::from(i) * 1000,
                        0,
                        ProbeOutcome::Success,
                        Some(base + f64::from(i % 7)),
                    ));
                }
            }
            for k in 0..3u64 {
                let mut e = routwatch::history::Entry::blank();
                e.download_bps = (40 + 10 * k) as f64 * 1e6;
                e.started_unix = 1_800_000_000 - 3600 * k;
                e.ended_unix = e.started_unix + 30;
                a.history.push(e);
            }
            for i in 0..8u64 {
                a.net.rates.push_back((
                    1_800_000_000_000 + i * 250,
                    30.0 + i as f64,
                    routwatch::speedtest::Phase::Download,
                ));
                a.net.rate_avg.push_back((30.0, 1));
            }
            a.speed_wall_start = 1_800_000_000_000;
            a.net.page = page;
            a.net.topo.view = view;
            a
        };
        let mut silent = Vec::new();
        let mut views = vec![(0, TopoView::Map), (1, TopoView::Map), (2, TopoView::Map)];
        views.extend([TopoView::Map, TopoView::Host, TopoView::Path].map(|v| (3, v)));
        views.extend([(4, TopoView::Map), (5, TopoView::Map)]);
        for (page, view) in views {
            let probe = setup(page, view);
            for (part, code) in footer_keys(&probe) {
                let (tx, rx) = channel();
                let mut a = setup(page, view);
                // A key that moves toward an end is pressed from the other
                // side of it, so its move is visible.
                let pre = match (page, view, code) {
                    (_, _, KeyCode::End) => Some(KeyCode::Up),
                    (2, _, KeyCode::Char('k')) => Some(KeyCode::Char('j')),
                    (3, TopoView::Path, KeyCode::Char('<')) => Some(KeyCode::Char('>')),
                    _ => None,
                };
                if let Some(p) = pre {
                    handle_key(&mut a, key(p), &tx);
                }
                let before = routwatch::ui::render_to_string(&a, 160, 45);
                let notice = a.notice.clone().map(|n| n.0);
                handle_key(&mut a, key(code), &tx);
                let what = format!("page {page} {view:?} {part:?} {code:?}");
                assert!(a.net.active().next().is_none(), "{what}: a run started");
                assert!(!a.speed_running, "{what}: a speed test ran");
                assert!(rx.try_recv().is_err(), "{what}: a worker command");
                assert!(
                    a.notice.as_ref().is_none_or(|(n, _)| !n.contains("report")),
                    "{what}: a report export"
                );
                let after = routwatch::ui::render_to_string(&a, 160, 45);
                let said = a.notice.clone().map(|n| n.0) != notice;
                // MAP and HOST keys act on the host model, which a binary test
                // cannot build; their effects are asserted in
                // `ui::topology::tests::map_and_host_keys_move_the_selection`.
                // Here they must still be taken by the page, never by a
                // global key.
                let model = page == 3
                    && view != TopoView::Path
                    && !matches!(
                        code,
                        KeyCode::Left | KeyCode::Right | KeyCode::Char('b' | 'z')
                    );
                if model {
                    let mut b = setup(page, view);
                    assert!(
                        super::network_key(&mut b, code),
                        "{what}: not taken by the page"
                    );
                } else if before == after && !said && !a.speed_confirm && a.input.is_none() {
                    silent.push(what);
                }
            }
        }
        assert!(silent.is_empty(), "footer keys with no effect: {silent:#?}");
    }

    #[test]
    fn topology_hints_have_handlers() {
        use routwatch::network::view::TopoView;
        let mut dead: Vec<String> = Vec::new();
        for view in [TopoView::Map, TopoView::Host, TopoView::Path] {
            let mut probe = bare_app();
            probe.select_tab(Tab::Network);
            probe.net.preview = true;
            probe.net.page = 3;
            probe.net.topo.view = view;
            assert_eq!(
                probe.net.page_kind(),
                Some(routwatch::network::view::NetworkPage::Topology)
            );
            let hints = probe.network_hints().to_string();
            for part in hints.split(" \u{b7} ") {
                let token = part.split_whitespace().next().unwrap_or("");
                for code in hinted_key(token) {
                    let mut app = bare_app();
                    app.select_tab(Tab::Network);
                    app.net.preview = true;
                    app.net.page = 3;
                    app.net.topo.view = view;
                    // `g` needs a destination before `net.trace` can take it.
                    app.net.target("127.0.0.1").unwrap();
                    app.net.topo.tracing = Some("127.0.0.1".into());
                    // Pressed through the real dispatch: a key the page
                    // does not take falls through to the global actions,
                    // so the page must own it.
                    let (tx, _rx) = channel();
                    if !super::network_key(&mut app, normalise_key(code)) {
                        dead.push(format!("{view:?} {part:?} ({code:?})"));
                    }
                    let mut again = bare_app();
                    again.select_tab(Tab::Network);
                    again.net.preview = true;
                    again.net.page = 3;
                    again.net.topo.view = view;
                    handle_key(&mut again, key(code), &tx);
                    assert!(
                        again.net.active().next().is_none() && !again.speed_confirm,
                        "{view:?} {part:?}: started a run"
                    );
                }
            }
        }
        assert!(
            dead.is_empty(),
            "Topology hints with no handler of their own: {dead:#?}"
        );
    }

    /// No Topology key starts a latency run, a speed test, a
    /// path trace (outside its own `g`), a report export or a worker
    /// command, in live-like, preview and replay state.
    #[test]
    fn topology_keys_never_start_a_run() {
        use routwatch::network::view::TopoView;
        for state in ["live", "preview", "replay"] {
            for view in [TopoView::Map, TopoView::Host, TopoView::Path] {
                // The keys are the view's own footer; `g` and `x` start and
                // stop the trace by design and are covered by the trace
                // tests. Uppercase letters ride along to catch a collision
                // with a global key after normalisation.
                let mut probe = bare_app();
                probe.select_tab(Tab::Network);
                probe.net.classic = false;
                probe.net.page = 3;
                probe.net.topo.view = view;
                let mut keys: Vec<KeyCode> = footer_keys(&probe)
                    .into_iter()
                    .map(|(_, k)| k)
                    .filter(|k| !matches!(k, KeyCode::Char('g' | 'x')))
                    .collect();
                let upper: Vec<KeyCode> = keys
                    .iter()
                    .filter_map(|k| match k {
                        KeyCode::Char(c) if c.is_ascii_lowercase() => {
                            Some(KeyCode::Char(c.to_ascii_uppercase()))
                        }
                        _ => None,
                    })
                    .filter(|k| *k != KeyCode::Char('T'))
                    .collect();
                keys.extend(upper);
                for code in keys {
                    let (tx, rx) = channel();
                    let mut app = bare_app();
                    app.select_tab(Tab::Network);
                    app.net.classic = false;
                    app.net.page = 3;
                    app.net.topo.view = view;
                    app.net.target("192.0.2.10").unwrap();
                    match state {
                        "preview" => app.net.preview = true,
                        "replay" => app.net.replay = Some(Default::default()),
                        _ => {}
                    }
                    handle_key(&mut app, key(code), &tx);
                    let what = format!("{state} {view:?} {code:?}");
                    assert!(
                        app.net.active().next().is_none(),
                        "{what}: a latency run started"
                    );
                    assert!(
                        !app.speed_running && !app.speed_confirm,
                        "{what}: a speed test"
                    );
                    assert!(app.net.topo.tracing.is_none(), "{what}: a trace started");
                    assert!(rx.try_recv().is_err(), "{what}: a worker command was sent");
                    assert!(
                        app.notice
                            .as_ref()
                            .is_none_or(|(n, _)| !n.contains("report")),
                        "{what}: a report export"
                    );
                }
            }
        }
        // The keys did what the footer says.
        let (tx, _rx) = channel();
        let mut app = bare_app();
        app.select_tab(Tab::Network);
        app.net.classic = false;
        app.net.page = 3;
        app.net.preview = true;
        handle_key(&mut app, key(KeyCode::Enter), &tx);
        assert!(app.net.topo.detail, "Enter opens the inspector");
        app.net.topo.view = TopoView::Host;
        handle_key(&mut app, key(KeyCode::Char('r')), &tx);
        assert!(
            app.net.topo.reread,
            "r asks for a host re-read, not a router poll"
        );
    }

    #[test]
    fn x_cancels_paused_monitoring() {
        use routwatch::network::engine::MeasureMode;
        use std::time::{Duration, Instant};
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut app = bare_app();
        app.select_tab(Tab::Network);
        app.net.page = 1;
        // Loopback ICMP: nothing leaves the host.
        app.net.target("127.0.0.1").unwrap();
        app.net.mode = MeasureMode::Periodic;
        app.net.start();
        assert_eq!(app.net.monitoring(), 1);
        app.net.monitor_pause();
        let t = Instant::now();
        while app.net.active().next().is_some() && t.elapsed() < Duration::from_secs(10) {
            app.net.drain();
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(app.net.paused_count(), 1, "parked by the pause");
        assert!(app.net.active().next().is_none(), "nothing live");
        handle_key(&mut app, key(KeyCode::Char('x')), &tx);
        assert_eq!(app.net.paused_count(), 0, "x reached the paused job");
        // The end of the speed test resumes nothing.
        app.net.monitor_resume();
        assert_eq!(app.net.active().count(), 0);
        assert_eq!(app.net.monitoring(), 0);
    }

    #[test]
    fn network_keys_route_through_handle_key() {
        use routwatch::network::{
            view::TopoView, MeasurePhase, MeasureSource, NetworkSample, ProbeKind, ProbeOutcome,
            ProbeRunId,
        };
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut app = bare_app();
        app.select_tab(Tab::Network);
        app.net.preview = true;
        // Topology: `b` toggles the legend (upper case arrives lowered),
        // `z` cycles the view.
        app.net.page = 3;
        handle_key(&mut app, key(KeyCode::Char('b')), &tx);
        assert!(app.net.topo.legend);
        handle_key(&mut app, shift_key('b'), &tx);
        assert!(!app.net.topo.legend, "B is lowered to b and closes it");
        handle_key(&mut app, key(KeyCode::Char('z')), &tx);
        assert_eq!(app.net.topo.view, TopoView::Host);
        // Diagnostics: `a` shows the attempts.
        app.net.page = 5;
        handle_key(&mut app, key(KeyCode::Char('a')), &tx);
        assert!(app.net.attempts_view);
        // Correlation: PageDown selects the newest event.
        app.net.target("192.0.2.10").unwrap();
        let target = app.net.key().unwrap().target.clone();
        for seq in 1..=4u32 {
            app.net.ingest(NetworkSample::new(
                ProbeRunId(1),
                seq,
                target.clone(),
                None,
                ProbeKind::Icmp,
                MeasureSource::Replay,
                MeasurePhase::Standalone,
                1_000_000 + 1000 * u64::from(seq),
                0,
                ProbeOutcome::NoReply,
                None,
            ));
        }
        app.net.page = 4;
        handle_key(&mut app, key(KeyCode::PageDown), &tx);
        assert!(app.net.event.is_some(), "a no-reply burst is an event");
        // The same keys elsewhere leave Network alone.
        let before = (
            app.net.topo.legend,
            app.net.attempts_view,
            app.net.topo.view,
        );
        app.net.page = 1;
        handle_key(&mut app, key(KeyCode::Char('b')), &tx);
        handle_key(&mut app, key(KeyCode::Char('z')), &tx);
        handle_key(&mut app, key(KeyCode::Char('a')), &tx);
        assert_eq!(
            (
                app.net.topo.legend,
                app.net.attempts_view,
                app.net.topo.view
            ),
            before
        );
        app.select_tab(Tab::Dashboard);
        handle_key(&mut app, key(KeyCode::Char('b')), &tx);
        assert!(!app.net.topo.legend);
    }

    /// Every key a hand can reach without Ctrl: letters both cases, the
    /// punctuation the handler binds, and the named keys.
    fn every_key() -> Vec<KeyEvent> {
        let mut keys: Vec<KeyEvent> = ('a'..='z')
            .filter(|c| !matches!(c, 'd' | 'q'))
            .flat_map(|c| [key(KeyCode::Char(c)), shift_key(c)])
            .collect();
        keys.extend(
            ['[', ']', '-', '+', ',', '?', '.', ' ', '/', '=']
                .into_iter()
                .map(|c| key(KeyCode::Char(c))),
        );
        keys.extend(
            [
                KeyCode::Enter,
                KeyCode::Backspace,
                KeyCode::Up,
                KeyCode::Down,
                KeyCode::Left,
                KeyCode::Right,
                KeyCode::PageUp,
                KeyCode::PageDown,
                KeyCode::Home,
                KeyCode::End,
            ]
            .into_iter()
            .map(key),
        );
        keys
    }

    /// The overlay only reads, so a key typed inside it reaches neither the
    /// worker nor a write gesture, with writes allowed and on the tab that
    /// writes. Live goes through `handle_key`; replay has no worker channel
    /// at all, so there the test pins that the overlay keeps its keys and its
    /// Esc closes it instead of ending the replay.
    #[test]
    fn the_radio_details_overlay_never_writes() {
        use super::radio_details_key;
        for tab in [Tab::Align, Tab::Signal, Tab::Bands] {
            let (tx, rx) = channel();
            let mut app = bare_app();
            app.allow_write = true;
            app.select_tab(tab);
            // A verified apply left an undo point, so `u` has a revert to
            // stage: the overlay must hold that key too.
            app.bands_supported = vec![1, 3, 5];
            app.bands_selected = vec![1];
            app.band_mode = "03".into();
            app.undo_full = Some(routwatch::app::UndoPoint {
                net_mode: "00".into(),
                bands: vec![1, 3],
                mask: "80000009".into(),
                option: None,
            });
            app.undo_mask = Some(vec![1, 3]);
            handle_key(&mut app, key(KeyCode::Char('d')), &tx);
            assert!(app.radio_details, "d opens the overlay on {tab:?}");
            for k in every_key() {
                handle_key(&mut app, k, &tx);
                assert!(
                    rx.try_recv().is_err(),
                    "{k:?} inside the overlay on {tab:?} reached the worker"
                );
                assert!(app.radio_details, "{k:?} closed the overlay on {tab:?}");
                assert_eq!(app.tab, tab, "{k:?} left {tab:?}");
                assert!(
                    matches!(app.write, routwatch::write::WriteState::Idle),
                    "{k:?} started a write on {tab:?}"
                );
                assert!(app.input.is_none() && !app.speed_confirm && !app.reset_confirm);
                assert!(!app.settings_open && !app.help && !app.events_open && !app.quit);
            }
            handle_key(&mut app, key(KeyCode::Esc), &tx);
            assert!(!app.radio_details, "Esc closes the overlay on {tab:?}");
            // The channel is watched: outside the overlay the same `r` asks
            // the worker for a read.
            handle_key(&mut app, key(KeyCode::Char('r')), &tx);
            assert!(
                matches!(rx.try_recv(), Ok(WorkerCmd::Refresh)),
                "the control key reached the worker"
            );

            let mut app = bare_app();
            app.select_tab(tab);
            assert!(radio_details_key(&mut app, KeyCode::Char('d')));
            assert!(
                app.radio_details,
                "d opens the overlay in replay on {tab:?}"
            );
            for k in every_key() {
                assert!(
                    radio_details_key(&mut app, k.code),
                    "{k:?} escaped the overlay in replay on {tab:?}"
                );
                assert!(app.radio_details && app.tab == tab);
            }
            assert!(
                !radio_details_key(&mut app, KeyCode::Char('q')),
                "q still ends the replay"
            );
            assert!(radio_details_key(&mut app, KeyCode::Esc));
            assert!(!app.radio_details, "Esc closes the overlay, not the replay");
            assert!(
                !radio_details_key(&mut app, KeyCode::Esc),
                "a closed overlay leaves Esc alone"
            );
            assert!(radio_details_key(&mut app, KeyCode::Char('d')));
            assert!(radio_details_key(&mut app, KeyCode::Char('d')));
            assert!(
                !app.radio_details,
                "d closes the overlay in replay on {tab:?}"
            );
        }
    }

    /// `d` opens the overlay only where it had no meaning: DNS still opens
    /// the DNS input, SMS still owns its delete, and a digit that leaves the
    /// radio tabs closes the overlay.
    #[test]
    fn the_radio_details_key_is_free_on_every_radio_tab() {
        let (tx, rx) = channel();
        {
            let tab = Tab::Dns;
            let mut app = bare_app();
            app.select_tab(tab);
            handle_key(&mut app, key(KeyCode::Char('d')), &tx);
            assert!(!app.radio_details, "d on {tab:?} is not the overlay");
            assert!(
                matches!(
                    app.form.as_ref().map(|f| f.kind),
                    Some(routwatch::viewers::FormKind::RouterDns)
                ),
                "d on {tab:?} still opens the DNS form"
            );
        }
        let mut app = bare_app();
        app.select_tab(Tab::Sms);
        handle_key(&mut app, key(KeyCode::Char('d')), &tx);
        assert!(!app.radio_details, "d on SMS is not the overlay");
        assert!(
            app.live_notice()
                .is_some_and(|n| n.contains(routwatch::worker::WRITES_OFF)),
            "d on SMS still asks for a delete, which a read-only session refuses"
        );
        for tab in [Tab::Align, Tab::Signal, Tab::Bands] {
            let mut app = bare_app();
            app.select_tab(tab);
            handle_key(&mut app, key(KeyCode::Char('d')), &tx);
            assert!(app.radio_details, "d on {tab:?} opens the overlay");
            handle_key(&mut app, key(KeyCode::Char('d')), &tx);
            assert!(!app.radio_details, "a second d on {tab:?} closes it");
            // Not over another overlay, and not from a summary view.
            app.help = true;
            handle_key(&mut app, key(KeyCode::Char('d')), &tx);
            assert!(!app.radio_details, "d does not open over the help");
            app.help = false;
            app.view = View::Gauges;
            handle_key(&mut app, key(KeyCode::Char('d')), &tx);
            assert!(!app.radio_details, "d does not open over a summary view");
            app.view = View::Full;
            // Not over a write review either: there `d` is not an answer.
            app.write = routwatch::write::WriteState::Confirming(app.band_intent());
            handle_key(&mut app, key(KeyCode::Char('d')), &tx);
            assert!(!app.radio_details, "d does not open over a write review");
            app.write = routwatch::write::WriteState::Idle;
            handle_key(&mut app, key(KeyCode::Char('d')), &tx);
            handle_key(&mut app, key(KeyCode::Char('3')), &tx);
            assert_eq!(app.tab, Tab::Traffic);
            assert!(
                !app.radio_details,
                "leaving the radio tabs closes the overlay"
            );
        }
        assert!(rx.try_recv().is_err(), "no d reached the worker");
    }

    #[test]
    fn the_radio_details_overlay_never_opens_over_a_confirmation() {
        let (tx, rx) = channel();
        let mut app = bare_app();
        app.allow_write = true;
        app.select_tab(Tab::Sms);
        app.on_extras(routwatch::model::DeviceExtras {
            sms_inbox: vec![routwatch::model::SmsMessage {
                index: Some("101".into()),
                phone: None,
                content: Some("body".into()),
                date: None,
                unread: true,
            }],
            ..Default::default()
        });
        handle_key(&mut app, key(KeyCode::Char('d')), &tx);
        assert!(app.sms.confirm.is_some(), "d staged the delete plan");
        // The plan is still staged on a radio tab: the overlay would paint
        // under its question, so `d` stays shut there.
        app.select_tab(Tab::Bands);
        app.sms.confirm = Some(routwatch::app::SmsPlan {
            op: routwatch::write::SmsOp::Delete,
            indices: vec!["101".into()],
        });
        handle_key(&mut app, key(KeyCode::Char('d')), &tx);
        assert!(
            !app.radio_details,
            "d must not open the overlay over a live SMS confirmation"
        );
        assert!(rx.try_recv().is_err(), "no worker command was sent");
    }

    use super::drain_events;
    use super::frame_due;
    use ratatui::crossterm::event::Event;
    use routwatch::app::LogLevel;
    use routwatch::write::{WriteIntent, WriteState};
    use std::collections::VecDeque;
    use std::time::Duration;

    /// The terminal queue the loop would have found waiting. `next` stands in
    /// for `event::poll` plus `event::read`; `None` is an empty queue.
    struct Keys {
        items: VecDeque<Event>,
        reads: usize,
    }

    impl Keys {
        fn new(items: Vec<Event>) -> Self {
            Self {
                items: items.into(),
                reads: 0,
            }
        }

        fn next(&mut self) -> Option<std::io::Result<Event>> {
            let ev = self.items.pop_front()?;
            self.reads += 1;
            Some(Ok(ev))
        }
    }

    #[test]
    fn a_batch_of_keys_is_drained_before_one_draw() {
        let (tx, _rx) = channel();
        let mut app = bare_app();
        for i in 0..12 {
            app.log(LogLevel::Info, format!("line {i}"));
        }
        // `i` opens the feed and follows it; `j` moves inside the feed.
        handle_key(&mut app, key(KeyCode::Char('i')), &tx);
        app.mark_drawn();

        let mut keys = Keys::new(vec![Event::Key(key(KeyCode::Char('j'))); 10]);
        let pass = drain_events(&mut app, &tx, || keys.next());
        assert!(pass.handled, "keys were waiting");
        assert_eq!(keys.reads, 10, "every queued key is read in one pass");
        assert_eq!(app.event_cursor(), Some(10), "ten j moved ten rows");

        let mut draws = 0;
        if frame_due(&app, Duration::ZERO) {
            draws += 1;
            app.mark_drawn();
        }
        assert_eq!(draws, 1, "a burst of ten keys costs one frame");
        assert!(
            !frame_due(&app, Duration::ZERO),
            "the frame clears the flag"
        );
    }

    #[test]
    fn a_key_that_changes_state_draws_before_the_next_pulse() {
        let (tx, _rx) = channel();
        let mut app = bare_app();
        app.mark_drawn();
        assert!(!frame_due(&app, Duration::ZERO), "nothing changed yet");

        let mut keys = Keys::new(vec![Event::Key(key(KeyCode::Char('3')))]);
        let pass = drain_events(&mut app, &tx, || keys.next());
        assert!(pass.handled);
        assert_eq!(app.tab, Tab::Traffic, "the key landed");
        assert!(
            frame_due(&app, Duration::ZERO),
            "the key owes a frame without waiting for the one second pulse"
        );
    }

    #[test]
    fn input_is_not_blocked_by_a_silent_worker() {
        let (tx, rx) = channel();
        let mut app = bare_app();
        // Nothing ever arrives on the worker channel, and the key still lands.
        assert!(rx.try_recv().is_err(), "the worker is silent");
        let mut keys = Keys::new(vec![Event::Key(key(KeyCode::Char('2')))]);
        let pass = drain_events(&mut app, &tx, || keys.next());
        assert!(pass.handled, "the key was handled");
        assert!(!pass.closed, "a silent worker is not a closed input");
        assert_eq!(app.tab, Tab::Bands);
    }

    #[test]
    fn tab_switch_does_not_clear_the_terminal() {
        let (tx, _rx) = channel();
        let mut app = bare_app();
        let mut keys = Keys::new(vec![Event::Key(key(KeyCode::Char('5')))]);
        let pass = drain_events(&mut app, &tx, || keys.next());
        assert_eq!(app.tab, Tab::Clients);
        assert!(
            !pass.resized,
            "a tab switch repaints the diff; it must not clear the terminal"
        );
    }

    #[test]
    fn browsing_a_list_never_posts_or_reads_disk_in_the_ui_handler() {
        let (tx, rx) = channel();
        let mut app = bare_app();
        app.tab = Tab::Clients;
        let mut keys = Keys::new(vec![Event::Key(key(KeyCode::Char('j'))); 10]);
        drain_events(&mut app, &tx, || keys.next());
        assert_eq!(keys.reads, 10);
        assert!(
            rx.try_recv().is_err(),
            "browsing a list sent nothing to the worker"
        );
    }

    /// Search, filter and Esc on Clients change the view only: nothing goes
    /// to the worker, and Esc drops exactly what narrowed the list.
    #[test]
    fn searching_and_filtering_clients_stays_in_the_ui() {
        let (tx, rx) = channel();
        let mut app = bare_app();
        app.tab = Tab::Clients;
        let script = [
            key(KeyCode::Char('/')),
            key(KeyCode::Char('a')),
            key(KeyCode::Char('b')),
            key(KeyCode::Enter),
            key(KeyCode::Char('f')),
            key(KeyCode::Char('f')),
        ];
        let mut keys = Keys::new(script.iter().cloned().map(Event::Key).collect());
        drain_events(&mut app, &tx, || keys.next());
        assert_eq!(app.client_query, "ab");
        assert_eq!(app.client_filter, routwatch::app::ClientFilter::Cable);
        assert!(app.client_narrowed());
        handle_key(&mut app, key(KeyCode::Esc), &tx);
        assert_eq!(app.client_query, "");
        assert_eq!(app.client_filter, routwatch::app::ClientFilter::All);
        assert!(!app.client_narrowed());
        assert!(rx.try_recv().is_err(), "the worker was never asked");
    }

    #[test]
    fn the_client_filter_visits_every_choice_once() {
        use routwatch::app::ClientFilter;
        let mut f = ClientFilter::All;
        let mut seen = Vec::new();
        for _ in 0..5 {
            f = f.next();
            seen.push(f);
        }
        assert_eq!(
            seen,
            [
                ClientFilter::Wifi,
                ClientFilter::Cable,
                ClientFilter::Only5,
                ClientFilter::Only24,
                ClientFilter::All
            ]
        );
    }

    #[test]
    fn the_retired_key_is_not_bound_and_not_in_help_or_the_status_bar() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut app = bare_app();
        let before = app.graph;
        for code in [KeyCode::Char('g'), KeyCode::Char('G')] {
            handle_key(&mut app, key(code), &tx);
            assert_eq!(app.graph, before, "g must no longer cycle a renderer");
        }
        // A key that does nothing is a lie: it goes from the help table too.
        for row in routwatch::ui::help::key_rows() {
            let text = format!("{} {} {}", row.keys, row.short, row.full);
            // The settings row still names the `graph` setting, which a config
            // file can set to braille or ascii; what it may not do is offer a
            // key that cycles between renderers this build no longer has.
            assert!(
                !text.contains("dots")
                    && !text.contains("bars")
                    && !text.contains("g graph")
                    && !text.contains("cycles the graph"),
                "help still offers a retired choice: {text}"
            );
            // `g` is bound once, to tracepath on the Topology PATH view.
            let binds_g = row.keys.split_whitespace().any(|k| k == "g");
            assert!(
                !binds_g || row.full.contains("tracepath"),
                "help still binds g: {text}"
            );
        }
        // And from every section's hint line.
        for tab in Tab::ALL {
            app.select_tab(tab);
            assert!(
                !tab.hints().contains("g graph"),
                "{tab:?} still advertises g: {}",
                tab.hints()
            );
        }
    }

    fn radio_extras() -> routwatch::model::DeviceExtras {
        routwatch::model::DeviceExtras {
            wifi_radios: vec![
                routwatch::model::WifiSwitch {
                    index: "0".into(),
                    id: String::new(),
                    enabled: Some(true),
                },
                routwatch::model::WifiSwitch {
                    index: "1".into(),
                    id: String::new(),
                    enabled: Some(false),
                },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn the_wifi_keys_refuse_without_allow_write() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = bare_app();
        app.select_tab(Tab::Device);
        app.on_extras(radio_extras());
        handle_key(&mut app, key(KeyCode::Char('f')), &tx);
        assert_eq!(app.write, WriteState::Idle, "{:?}", app.write);
        assert!(
            app.live_notice().unwrap_or("").contains("--allow-write"),
            "{:?}",
            app.live_notice()
        );
        // Writing on, but the radios were never read: no guess, no modal.
        app.allow_write = true;
        app.extras = None;
        handle_key(&mut app, key(KeyCode::Char('f')), &tx);
        assert_eq!(app.write, WriteState::Idle, "{:?}", app.write);
        assert!(
            app.live_notice().unwrap_or("").contains("press R"),
            "{:?}",
            app.live_notice()
        );
        assert!(rx.try_recv().is_err(), "nothing reaches the worker");
    }

    /// README.md and docs/keys.md promise that without
    /// `--allow-write` the write keys send nothing. The gate is per key, so
    /// every key that can reach `WorkerCmd` is asked here, and the failure
    /// names the keys that got through rather than stopping at the first.
    #[test]
    fn no_write_key_reaches_the_worker_without_allow_write() {
        use super::WorkerCmd;
        use routwatch::app::UndoPoint;
        let mut leaked: Vec<String> = Vec::new();

        let mut check = |name: &str, setup: &dyn Fn(&mut App), keys: &[KeyEvent]| {
            let (tx, rx) = std::sync::mpsc::channel();
            let mut app = bare_app();
            assert!(!app.allow_write, "the default session is read only");
            setup(&mut app);
            for k in keys {
                handle_key(&mut app, *k, &tx);
            }
            while let Ok(cmd) = rx.try_recv() {
                // Pause, Dump and Ping are not router writes.
                if matches!(
                    cmd,
                    WorkerCmd::ApplyBands { .. }
                        | WorkerCmd::ApplyDns { .. }
                        | WorkerCmd::Restart
                        | WorkerCmd::ApplyWifi { .. }
                        | WorkerCmd::Renew { .. }
                ) {
                    leaked.push(name.to_string());
                    break;
                }
            }
        };

        let bands = |app: &mut App| {
            app.select_tab(Tab::Bands);
            app.snap = Some(routwatch::model::Snapshot::default());
            app.bands_supported = vec![1, 3, 5];
            app.bands_selected = vec![1];
            app.band_mode = "03".into();
        };
        check(
            "Bands a then y",
            &bands,
            &[key(KeyCode::Char('a')), key(KeyCode::Char('y'))],
        );
        check(
            "Bands u",
            &|app: &mut App| {
                bands(app);
                app.undo_full = Some(UndoPoint {
                    net_mode: "00".into(),
                    bands: vec![1, 3],
                    mask: "80000009".into(),
                    option: None,
                });
                app.undo_mask = Some(vec![1, 3]);
            },
            &[key(KeyCode::Char('u'))],
        );

        let dns = |app: &mut App| {
            app.select_tab(Tab::Dns);
            app.snap = Some(routwatch::model::Snapshot::default());
            // The Custom row opens a text prompt instead of a confirmation.
            let mut guard = 0;
            while app.dns_preset_is_custom() && guard < 16 {
                app.dns_preset_move(1);
                guard += 1;
            }
        };
        check(
            "Dns z then y",
            &dns,
            &[key(KeyCode::Char('z')), key(KeyCode::Char('y'))],
        );
        check(
            "Dns Shift+D then y",
            &dns,
            &[shift_key('d'), key(KeyCode::Char('y'))],
        );
        check(
            "Dns enter then y",
            &dns,
            &[key(KeyCode::Enter), key(KeyCode::Char('y'))],
        );
        check(
            "Dns a then y",
            &dns,
            &[key(KeyCode::Char('a')), key(KeyCode::Char('y'))],
        );

        let mut restart: Vec<KeyEvent> = vec![key(KeyCode::Char('b'))];
        restart.extend(App::restart_word().chars().map(|c| key(KeyCode::Char(c))));
        restart.push(key(KeyCode::Enter));
        check(
            "Device b then the restart word",
            &|app: &mut App| app.select_tab(Tab::Device),
            &restart,
        );
        check(
            "Device Shift+W then y",
            &|app: &mut App| app.select_tab(Tab::Device),
            &[shift_key('w'), key(KeyCode::Char('y'))],
        );

        assert!(
            leaked.is_empty(),
            "these keys wrote to the router in a read-only session: {leaked:?}"
        );
    }

    #[test]
    fn the_wifi_key_opens_the_confirm_modal() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = bare_app();
        app.select_tab(Tab::Device);
        app.allow_write = true;
        app.on_extras(radio_extras());
        // Lowercase f: the first radio, on now, so the intent turns it off, and it
        // is the only one on.
        handle_key(&mut app, key(KeyCode::Char('f')), &tx);
        assert_eq!(
            app.write,
            WriteState::Confirming(WriteIntent::SetWifi {
                index: "0".into(),
                on: false,
                last_on: true,
            })
        );
        app.write = WriteState::Idle;
        // Shift+F arrives as Char('F') with SHIFT: the second radio, off now.
        handle_key(&mut app, shift_key('f'), &tx);
        assert_eq!(
            app.write,
            WriteState::Confirming(WriteIntent::SetWifi {
                index: "1".into(),
                on: true,
                last_on: false,
            })
        );
        assert!(rx.try_recv().is_err(), "the confirm sends nothing");
    }

    /// `W` renews from the Device tab alone: on another tab it stays inert, with
    /// writing off it says why, and it sends nothing until the user confirms.
    #[test]
    fn the_renew_key_opens_a_confirmed_write_and_is_inert_elsewhere() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = bare_app();
        app.select_tab(Tab::Device);

        // Writing off: refused out loud, and nothing opens.
        handle_key(&mut app, shift_key('w'), &tx);
        assert_eq!(app.write, WriteState::Idle, "{:?}", app.write);
        assert!(
            app.live_notice().unwrap_or("").contains("--allow-write"),
            "a refused key must say why: {:?}",
            app.live_notice()
        );

        // Writing on but no sample yet: the confirm has nothing to compare.
        app.allow_write = true;
        handle_key(&mut app, shift_key('w'), &tx);
        assert_eq!(app.write, WriteState::Idle, "{:?}", app.write);
        assert!(
            app.live_notice().unwrap_or("").contains("snapshot"),
            "the second refusal must say why too: {:?}",
            app.live_notice()
        );

        app.on_snapshot(
            serde_json::from_str(include_str!("../fixtures/sample-snapshot.json"))
                .expect("fixture snapshot"),
            0,
        );
        handle_key(&mut app, shift_key('w'), &tx);
        assert!(
            matches!(app.write, WriteState::Confirming(WriteIntent::RenewIp)),
            "{:?}",
            app.write
        );
        assert!(
            rx.try_recv().is_err(),
            "the confirm sends nothing to the worker"
        );

        // The key belongs to the Device tab: elsewhere it is unbound.
        app.write = WriteState::Idle;
        app.select_tab(Tab::Dashboard);
        handle_key(&mut app, shift_key('w'), &tx);
        assert_eq!(
            app.write,
            WriteState::Idle,
            "W must be inert outside the Device tab"
        );
    }

    /// The dashboard's own hint and the clients panel footer promise `j/k`,
    /// `enter open`, `s sort` and `f filter`; every one of them has an arm.
    #[test]
    fn the_dashboard_keys_the_hint_advertises_work() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = bare_app();
        app.on_snapshot(
            serde_json::from_str(include_str!("../fixtures/sample-snapshot.json"))
                .expect("fixture snapshot"),
            0,
        );
        app.select_tab(Tab::Dashboard);

        // j/k move the row under the dashboard's own cursor.
        assert_eq!(app.dash_sel, 0, "the table starts on its first row");
        handle_key(&mut app, key(KeyCode::Char('j')), &tx);
        assert_eq!(app.dash_sel, 1, "j moves the dashboard cursor");
        handle_key(&mut app, key(KeyCode::Char('k')), &tx);
        assert_eq!(app.dash_sel, 0, "k moves it back");

        // s sort: the order changes and the change is named, because this
        // footer does not print the active key the way the Clients tab does.
        let before = app.client_sort;
        handle_key(&mut app, key(KeyCode::Char('s')), &tx);
        assert_ne!(app.client_sort, before, "s must sort the table");
        assert!(
            app.live_notice().unwrap_or("").contains("sorted by"),
            "the new order must be named: {:?}",
            app.live_notice()
        );
        assert!(
            !app.settings_open,
            "s on the dashboard sorts; it must not open the settings overlay"
        );

        // f filter narrows the rows to one band.
        let before = app.dash_filter;
        handle_key(&mut app, key(KeyCode::Char('f')), &tx);
        assert_ne!(app.dash_filter, before, "f must change the filter");
        assert!(
            app.live_notice().unwrap_or("").contains("only"),
            "the new filter must be named: {:?}",
            app.live_notice()
        );

        // Shift+S is still the way into the settings overlay from here.
        handle_key(&mut app, shift_key('s'), &tx);
        assert!(app.settings_open, "Shift+S must still open the settings");
        app.settings_open = false;

        // enter opens the row under the cursor in the Clients tab, with that
        // client selected there.
        app.dash_filter = routwatch::app::DashFilter::All;
        app.dash_sel = 0;
        app.dash_cursor(1);
        let wanted = routwatch::ui::hosts_view::dash_rows(&app)
            .get(app.dash_sel)
            .and_then(|r| r.key());
        assert!(wanted.is_some(), "the fixture ships client addresses");
        handle_key(&mut app, key(KeyCode::Enter), &tx);
        assert_eq!(app.tab, Tab::Clients, "enter opens the Clients tab");
        let rows = routwatch::ui::hosts_view::host_rows(&app);
        let shown = app.selected_host(&rows).and_then(|i| rows[i].key());
        assert_eq!(shown, wanted, "the opened row is the one under the cursor");
        assert!(
            rx.try_recv().is_err(),
            "opening a row sends nothing to the worker"
        );
    }

    #[test]
    fn net_frame_retained_runs_scroll() {
        let mut a = bare_app();
        a.select_tab(Tab::Network);
        a.net.page = 2;
        a.history = vec![routwatch::history::Entry::blank(); routwatch::history::KEEP];
        for _ in 0..=a.history.len() {
            assert!(super::network_key(&mut a, KeyCode::Down));
        }
        assert_eq!(a.net.history_index, a.history.len() - 1);
        assert!(super::network_key(&mut a, KeyCode::End));
        assert_eq!(a.net.history_index, 0);
    }

    #[test]
    fn net_ui_arrows_keep_the_main_tab_and_never_request_a_probe() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = bare_app();
        app.select_tab(Tab::Network);
        for name in [
            "LATENCY",
            "SPEED & QUALITY",
            "TOPOLOGY",
            "CORRELATION",
            "DIAGNOSTICS",
            "OVERVIEW",
        ] {
            handle_key(&mut app, key(KeyCode::Right), &tx);
            assert_eq!(app.tab, Tab::Network);
            let text = routwatch::ui::render_to_string(&app, 120, 40);
            assert!(text.contains(name), "{name} missing: {text}");
            assert!(rx.try_recv().is_err());
        }
        handle_key(&mut app, key(KeyCode::Char('c')), &tx);
        assert!(routwatch::ui::render_to_string(&app, 120, 40).contains("TEST"));
        handle_key(&mut app, key(KeyCode::Char('c')), &tx);
        assert!(routwatch::ui::render_to_string(&app, 120, 40).contains("OVERVIEW"));
        handle_key(&mut app, key(KeyCode::Char(']')), &tx);
        assert!(matches!(rx.try_recv(), Ok(WorkerCmd::SetInterval(_))));
    }

    #[test]
    fn t_cycles_the_theme_from_any_section_without_opening_a_prompt() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut app = bare_app();
        app.select_tab(Tab::Network);
        let before = app.theme.id.clone();
        handle_key(&mut app, key(KeyCode::Char('t')), &tx);
        assert_ne!(app.theme.id, before, "t must cycle the theme");
        assert!(
            app.input.is_none(),
            "t must not open the ping prompt any more"
        );
        assert!(
            app.live_notice().unwrap_or("").contains("theme "),
            "the change must be announced, got {:?}",
            app.live_notice()
        );

        // The handler is case-free, so Shift+T does the same from another tab.
        app.select_tab(Tab::Bands);
        let before = app.theme.id.clone();
        handle_key(&mut app, key(KeyCode::Char('T')), &tx);
        assert_ne!(app.theme.id, before, "T must cycle too");
        assert_eq!(
            app.theme.id, "auto",
            "the requested name is what the cycle reports"
        );
    }

    #[test]
    fn network_phase1() {
        // Opening the Network tab measures nothing by itself.
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = bare_app();
        app.select_tab(Tab::Network);
        assert!(rx.try_recv().is_err(), "selecting the tab sends no command");
        app.net.page = 2;

        // Pings in a row: each carries its own run, and only the latest
        // run's answer is shown.
        let mut runs = Vec::new();
        for _ in 0..2 {
            handle_key(&mut app, key(KeyCode::Char('p')), &tx);
            handle_key(&mut app, key(KeyCode::Enter), &tx);
            match rx.try_recv() {
                Ok(WorkerCmd::Ping(run, host)) => {
                    assert_eq!(host, "1.1.1.1");
                    runs.push(run);
                }
                other => panic!("expected a ping command, got {other:?}"),
            }
        }
        assert_ne!(runs[0], runs[1]);
        assert_eq!(app.ping_runs.current(), Some(runs[1]));
        let answer = |host: &str| routwatch::worker::PingOutcome {
            host: host.into(),
            sent: 3,
            received: 3,
            loss_pct: 0,
            avg_ms: Some(1.0),
            ok: true,
            detail: "3/3 replies".into(),
        };
        drain_one(
            &mut app,
            routwatch::worker::Ev::Ping(runs[0], answer("old")),
        );
        assert!(app.ping.is_none(), "the replaced run's answer is dropped");
        drain_one(
            &mut app,
            routwatch::worker::Ev::Ping(runs[1], answer("new")),
        );
        assert_eq!(app.ping.as_ref().map(|p| p.host.as_str()), Some("new"));
        drain_one(
            &mut app,
            routwatch::worker::Ev::Ping(runs[1], answer("again")),
        );
        assert_eq!(
            app.ping.as_ref().map(|p| p.host.as_str()),
            Some("new"),
            "a run's answer is taken once"
        );
    }

    #[test]
    fn network_phase2() {
        // The ping form refuses an option-like target before any command.
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = bare_app();
        app.select_tab(Tab::Network);
        app.net.page = 2;
        handle_key(&mut app, key(KeyCode::Char('p')), &tx);
        handle_key(&mut app, key(KeyCode::Down), &tx);
        for c in "-W".chars() {
            handle_key(&mut app, key(KeyCode::Char(c)), &tx);
        }
        handle_key(&mut app, key(KeyCode::Enter), &tx);
        assert!(rx.try_recv().is_err(), "no ping command for an option");
        assert_eq!(app.ping_runs.current(), None, "no run was opened");
        let error = app.form.as_ref().and_then(|f| f.error.clone());
        assert!(
            error
                .as_ref()
                .is_some_and(|e| e.1.contains("refusing target")),
            "{error:?}"
        );
    }

    #[test]
    fn network_phase3() {
        use routwatch::network::speed::{LoadedLatency, PhaseTimeline, SpeedPhase};
        use routwatch::network::ProbeRunId;
        // A finished run's phases reach the saved history row through the
        // real drain loop, and a row without them stays legacy.
        let dir = std::env::temp_dir().join(format!("rw-bin-phase3-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut app = bare_app();
        app.history_writable = true;
        app.history_path = Some(dir.join("speed-history.jsonl"));
        app.speed_context = Some(routwatch::app::SpeedContext::default());
        let mut timeline = PhaseTimeline::default();
        timeline.push(ProbeRunId(5), SpeedPhase::IdleBaseline, 0, 4_000);
        let latency = LoadedLatency::build(ProbeRunId(5), "192.0.2.1", timeline, &[], &[], None);
        let run = |latency| routwatch::worker::SpeedRun {
            result: routwatch::speedtest::SpeedResult {
                download_bps: 1.0,
                at_unix: 1_763_300_000,
                ..Default::default()
            },
            elapsed: std::time::Duration::from_secs(9),
            pings: routwatch::history::Pings {
                host: Some("192.0.2.1".into()),
                latency,
                ..Default::default()
            },
        };
        app.speed_run += 1;
        let id = app.speed_run;
        drain_one(
            &mut app,
            routwatch::worker::Ev::SpeedDone(id, Ok(Box::new(run(Some(latency.clone()))))),
        );
        assert_eq!(app.history[0].latency.as_ref(), Some(&latency));
        assert_eq!(
            app.history[0]
                .latency
                .as_ref()
                .and_then(|l| l.phase(SpeedPhase::Recovery))
                .map(|p| p.coverage),
            Some(routwatch::network::speed::PhaseCoverage::NotMeasured),
            "no probe runs after the transfer, and the row says so"
        );
        app.speed_run += 1;
        let id = app.speed_run;
        drain_one(
            &mut app,
            routwatch::worker::Ev::SpeedDone(id, Ok(Box::new(run(None)))),
        );
        assert!(app.history[0].latency.is_none(), "nothing is invented");
        let text = std::fs::read_to_string(dir.join("speed-history.jsonl")).unwrap();
        assert_eq!(text.lines().count(), 2);
        assert!(text.lines().next().unwrap().contains("\"latency\""));
        assert!(!text.lines().nth(1).unwrap().contains("\"latency\""));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn network_phase4() {
        use routwatch::network::radio::NetworkAppendix;
        use routwatch::network::{
            MeasurePhase, MeasureSource, NetworkSample, ProbeKind, ProbeOutcome, ProbeRunId,
            ProbeTarget, TargetKind,
        };
        // `replay --json --redact` keeps the appendix and hides the user's
        // target; a frame without one stays without one.
        let sample = NetworkSample::new(
            ProbeRunId(1),
            0,
            ProbeTarget {
                kind: TargetKind::User,
                host: "example.invalid".into(),
                port: None,
            },
            Some("192.0.2.9".into()),
            ProbeKind::Icmp,
            MeasureSource::Tui,
            MeasurePhase::Standalone,
            1_700_000_000_000,
            0,
            ProbeOutcome::Success,
            Some(12.0),
        );
        let mut with =
            routwatch::record::RecordFrame::new(1, routwatch::model::Snapshot::default());
        with.network = Some(NetworkAppendix::new(vec![sample], vec![]));
        let without = routwatch::record::RecordFrame::new(2, routwatch::model::Snapshot::default());
        let out = super::redacted_frames(vec![with, without]);
        let a = out[0]
            .network
            .as_ref()
            .expect("the appendix survives redaction");
        assert_eq!(a.samples.len(), 1);
        assert_eq!(a.samples[0].target.host, "(target 1)");
        assert_eq!(a.samples[0].addr.as_deref(), Some("(hidden)"));
        assert_eq!(a.samples[0].rtt_ms, Some(12.0), "the measurement stays");
        assert!(out[1].network.is_none());
        let text = serde_json::to_string(&out).unwrap();
        assert!(!text.contains("example.invalid") && !text.contains("192.0.2.9"));
    }

    /// Feed one worker event through the real drain loop.
    fn drain_one(app: &mut App, ev: routwatch::worker::Ev) {
        let (etx, erx) = std::sync::mpsc::channel();
        etx.send(ev).unwrap();
        super::drain(app, &erx);
    }

    #[test]
    fn a_typing_prompt_keeps_t_for_itself() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut app = bare_app();
        app.select_tab(Tab::Network);
        app.net.page = 2;
        handle_key(&mut app, key(KeyCode::Char('p')), &tx);
        handle_key(&mut app, key(KeyCode::Down), &tx);
        assert!(
            routwatch::viewers::form_typing(&app),
            "p must open the ping form on Network, its typed line takes letters"
        );

        let before = app.theme.id.clone();
        handle_key(&mut app, key(KeyCode::Char('t')), &tx);
        assert_eq!(app.theme.id, before, "typing must not cycle the theme");
        let typed = app
            .form
            .as_ref()
            .and_then(|f| f.text(0))
            .unwrap_or_default();
        assert!(
            typed.ends_with('t'),
            "the letter belongs to the form, got {typed:?}"
        );
    }

    #[test]
    fn p_pings_on_speed_and_shift_p_pauses_from_any_section() {
        let (tx, _rx) = std::sync::mpsc::channel();

        // `p` pings from Speed & Quality and names that page elsewhere.
        for tab in [Tab::Network, Tab::Dashboard, Tab::Bands] {
            let mut app = bare_app();
            app.select_tab(tab);
            app.net.page = 2;
            handle_key(&mut app, key(KeyCode::Char('p')), &tx);
            assert_eq!(app.form.is_some(), tab == Tab::Network, "{tab:?}");
            assert!(!app.paused, "p must not pause on {tab:?}");
        }

        // `P` pauses everywhere, including Network.
        for tab in [Tab::Network, Tab::Dashboard] {
            let mut app = bare_app();
            app.select_tab(tab);
            handle_key(&mut app, shift_key('p'), &tx);
            assert!(app.paused, "P must pause on {tab:?}");
            assert!(app.form.is_none(), "P must not open a form on {tab:?}");
        }
    }

    #[test]
    fn the_undo_key_answers_over_a_settled_verdict() {
        use routwatch::write::WriteState;
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut app = App::new(
            routwatch::theme::by_name("dark"),
            routwatch::theme::GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.select_tab(Tab::Bands);
        app.bands_supported = vec![1, 3, 5];
        app.bands_selected = vec![1];
        app.undo_mask = Some(vec![1, 3]);
        app.settle_write(WriteState::Success {
            intent: app.band_intent(),
            note: "verified".into(),
        });
        assert!(matches!(app.write, WriteState::Success { .. }));

        handle_key(&mut app, key(KeyCode::Char('u')), &tx);
        assert_eq!(
            app.bands_selected,
            vec![1, 3],
            "u must reach undo even while the verdict banner is up"
        );
        assert!(
            matches!(app.write, WriteState::Idle),
            "the banner yields after the undo key"
        );
    }

    #[test]
    fn the_undo_key_sends_the_saved_four_values_back_forced() {
        use routwatch::app::UndoPoint;
        use routwatch::write::WriteState;
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = App::new(
            routwatch::theme::by_name("dark"),
            routwatch::theme::GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.select_tab(Tab::Bands);
        app.allow_write = true;
        app.bands_supported = vec![1, 3, 5];
        app.bands_selected = vec![1];
        app.band_mode = "03".into();
        // The device carried these four values before the apply that landed.
        app.undo_full = Some(UndoPoint {
            net_mode: "00".into(),
            bands: vec![1, 3],
            mask: "80000009".into(),
            option: None,
        });
        app.undo_mask = Some(vec![1, 3]);
        app.settle_write(WriteState::Success {
            intent: app.band_intent(),
            note: "verified".into(),
        });
        assert!(matches!(app.write, WriteState::Success { .. }));

        // `u` stages the revert for review; `y` is the key that sends it.
        handle_key(&mut app, key(KeyCode::Char('u')), &tx);
        assert!(rx.try_recv().is_err(), "u alone sends nothing");
        assert!(
            matches!(app.write, WriteState::Confirming(_)),
            "u opens the review"
        );
        handle_key(&mut app, key(KeyCode::Char('y')), &tx);
        match rx.try_recv() {
            Ok(WorkerCmd::ApplyBands {
                payload,
                force,
                intent,
            }) => {
                assert!(
                    force,
                    "the mask is already the target: the write must be forced"
                );
                assert_eq!(payload.network_mode, "00", "the saved mode goes back");
                assert_eq!(payload.lte_band, "80000009", "the saved mask goes back");
                assert_eq!(
                    payload.network_option, None,
                    "the saved option goes back, null included"
                );
                match intent {
                    routwatch::write::WriteIntent::ApplyBands { mask, mode, .. } => {
                        assert_eq!(mask, "80000009");
                        assert_eq!(mode, "00");
                    }
                    other => panic!("{other:?}"),
                }
            }
            _ => panic!("y after u must send one apply, and only one"),
        }
        assert!(rx.try_recv().is_err(), "one apply, not two");
        assert!(
            matches!(app.write, WriteState::Pending { .. }),
            "the revert is a write in flight, not a note"
        );
        assert_eq!(
            app.bands_selected,
            vec![1, 3],
            "the tick list follows the point being written"
        );
    }

    /// `u` is a revert, and a revert is a write: no command may reach the
    /// worker until its review is answered.
    #[test]
    fn the_undo_key_asks_before_it_writes() {
        use routwatch::app::UndoPoint;
        use routwatch::write::WriteState;
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = App::new(
            routwatch::theme::by_name("dark"),
            routwatch::theme::GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.select_tab(Tab::Bands);
        app.allow_write = true;
        app.bands_supported = vec![1, 3, 5];
        app.bands_selected = vec![1];
        app.band_mode = "03".into();
        app.undo_full = Some(UndoPoint {
            net_mode: "00".into(),
            bands: vec![1, 3],
            mask: "80000009".into(),
            option: None,
        });
        app.undo_mask = Some(vec![1, 3]);
        app.settle_write(WriteState::Success {
            intent: app.band_intent(),
            note: "verified".into(),
        });

        handle_key(&mut app, key(KeyCode::Char('u')), &tx);
        assert!(
            rx.try_recv().is_err(),
            "u reaches the device only through a confirmation, like every other write"
        );
        assert_eq!(
            app.bands_selected,
            vec![1, 3],
            "the restore lands in the draft the next confirmation would carry"
        );

        handle_key(&mut app, key(KeyCode::Esc), &tx);
        assert!(rx.try_recv().is_err(), "Esc sends nothing");
    }

    /// A cancelled review keeps the undo point: the revert can still be staged
    /// again, and neither `n` nor `Esc` sends anything.
    #[test]
    fn a_cancelled_undo_review_sends_nothing() {
        use routwatch::app::UndoPoint;
        use routwatch::write::WriteState;
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = App::new(
            routwatch::theme::by_name("dark"),
            routwatch::theme::GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.select_tab(Tab::Bands);
        app.allow_write = true;
        app.bands_supported = vec![1, 3, 5];
        app.bands_selected = vec![1];
        app.undo_full = Some(UndoPoint {
            net_mode: "00".into(),
            bands: vec![1, 3],
            mask: "80000009".into(),
            option: None,
        });
        app.undo_mask = Some(vec![1, 3]);
        for answer in [KeyCode::Char('n'), KeyCode::Esc] {
            handle_key(&mut app, key(KeyCode::Char('u')), &tx);
            assert!(
                matches!(app.write, WriteState::Confirming(_)),
                "u opens the review before {answer:?}"
            );
            assert!(app.undo_staged.is_some(), "the review holds the revert");
            handle_key(&mut app, key(answer), &tx);
            assert!(rx.try_recv().is_err(), "{answer:?} sends nothing");
            assert!(
                matches!(app.write, WriteState::Idle),
                "{answer:?} closes it"
            );
            assert!(
                app.undo_staged.is_none(),
                "{answer:?} drops the staged revert"
            );
            assert!(
                app.undo_payload().is_some(),
                "{answer:?} keeps the undo point for another try"
            );
        }
    }

    /// A DNS tab whose only server is `server`, with its own slot.
    fn dns_app(server: &std::net::UdpSocket, tag: &str) -> App {
        let root = std::env::temp_dir().join(format!("routwatch-tab-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(root.join("etc")).unwrap();
        std::fs::write(root.join("etc/resolv.conf"), "nameserver 127.0.0.1\n").unwrap();
        let mut app = bare_app();
        app.select_tab(Tab::Dns);
        app.dns.root = root;
        app.dns.port = server.local_addr().unwrap().port();
        app.dns.gate = routwatch::network::probe::ProbeSupervisor::new(1);
        app
    }

    /// Answers every query of a loopback socket and counts them.
    fn dns_responder() -> (
        std::net::UdpSocket,
        std::sync::Arc<std::sync::atomic::AtomicUsize>,
    ) {
        let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let (server, seen) = (socket.try_clone().unwrap(), std::sync::Arc::default());
        let count: std::sync::Arc<std::sync::atomic::AtomicUsize> = std::sync::Arc::clone(&seen);
        std::thread::spawn(move || {
            let mut buf = [0u8; 600];
            while let Ok((n, from)) = server.recv_from(&mut buf) {
                count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                buf[2..4].copy_from_slice(&[0x81, 0x80]);
                let _ = server.send_to(&buf[..n], from);
            }
        });
        (socket, seen)
    }

    fn typed(app: &mut App, keys: &str) {
        let (tx, _rx) = std::sync::mpsc::channel();
        for c in keys.chars() {
            handle_key(app, key(KeyCode::Char(c)), &tx);
        }
    }

    #[test]
    fn dns_tab_sends_nothing_before_m() {
        let (socket, seen) = dns_responder();
        let sent = || seen.load(std::sync::atomic::Ordering::SeqCst);
        let mut app = dns_app(&socket, "m");
        app.select_tab(Tab::Traffic);
        typed(&mut app, "8rn");
        let (tx, _rx) = std::sync::mpsc::channel();
        handle_key(&mut app, key(KeyCode::Esc), &tx);
        assert!(app.dns.refresh_list());
        std::thread::sleep(Duration::from_millis(300));
        assert!(!app.drain_dns());
        assert_eq!(sent(), 0, "opening, waiting and refreshing send nothing");

        typed(&mut app, "m");
        typed(&mut app, "1");
        let since = std::time::Instant::now();
        while !app.drain_dns() {
            assert!(since.elapsed() < Duration::from_secs(30));
            std::thread::sleep(Duration::from_millis(20));
        }
        // The warm-up, two groups of ten and the software question. The tab
        // was left meanwhile, and the run went on.
        assert_eq!(sent(), 22);
        let (report, at) = app.dns.report.as_ref().expect("a finished run");
        assert_eq!(report.repeated.answers, 10);
        assert!(*at >= report.new_names.queries[9].at_unix_ms.unwrap());
        let _ = std::fs::remove_dir_all(&app.dns.root);
    }

    #[test]
    fn dns_tab_x_stops_the_run_and_keeps_the_last_result() {
        // Bound and mute, so the run waits for its first answer.
        let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let mut app = dns_app(&socket, "x");
        typed(&mut app, "x");
        assert_eq!(app.live_notice(), Some("no DNS measurement is running"));
        let old = routwatch::network::dns::run_dns(
            &routwatch::network::dns::DnsPlanRun::new(
                routwatch::network::dns::resolvers_from(&app.dns.root, None),
                Err("none"),
                "example.com",
                1,
            )
            .unwrap(),
            &routwatch::network::probe::ProbeSupervisor::new(1),
            &std::sync::atomic::AtomicBool::new(true),
        )
        .unwrap();
        app.dns.report = Some((old.clone(), 7));
        typed(&mut app, "m");
        assert!(app.dns.seconds().is_some());
        typed(&mut app, "x");
        assert_eq!(app.live_notice(), Some("DNS measurement stopped"));
        assert!(app.dns.seconds().is_none() && !app.drain_dns());
        assert_eq!(app.dns.report, Some((old, 7)));
        let _ = std::fs::remove_dir_all(&app.dns.root);
    }

    #[test]
    fn dns_tab_and_the_speed_test_exclude_each_other() {
        let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let mut app = dns_app(&socket, "speed");
        for (running, confirm) in [(true, false), (false, true)] {
            (app.speed_running, app.speed_confirm) = (running, confirm);
            app.begin_dns_measure();
            assert!(app.dns.seconds().is_none(), "{running} {confirm}");
            assert!(app.live_notice().unwrap().contains("speed test is running"));
        }
        (app.speed_running, app.speed_confirm) = (false, false);
        typed(&mut app, "m");
        assert!(app.dns.seconds().is_some());
        assert!(!app.begin_speed_test() && !app.speed_confirm);
        assert!(app.live_notice().unwrap().contains("DNS measurement"));
        typed(&mut app, "x");
        // A stopped run whose slot is still held counts as well.
        let held = loop {
            if let Some(slot) = app.dns.gate.try_acquire() {
                break slot;
            }
        };
        assert!(!app.begin_speed_test());
        drop(held);
        assert!(app.begin_speed_test());
        let _ = std::fs::remove_dir_all(&app.dns.root);
    }

    #[test]
    fn dns_tab_measures_only_on_its_own_visible_panels() {
        let (socket, seen) = dns_responder();
        for setup in [
            (|a: &mut App| a.select_tab(Tab::Traffic)) as fn(&mut App),
            |a| a.help = true,
            |a| a.events_open = true,
            |a| a.view = View::Lite,
            |a| a.net.preview = true,
            |a| a.net.replay = Some(1),
        ] {
            let mut app = dns_app(&socket, "guard");
            setup(&mut app);
            typed(&mut app, "m");
            assert!(app.dns.seconds().is_none());
            let _ = std::fs::remove_dir_all(&app.dns.root);
        }
        assert_eq!(seen.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    #[test]
    fn dns_tab_says_that_the_router_hides_its_setting() {
        let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let mut app = dns_app(&socket, "hidden");
        let (tx, _rx) = std::sync::mpsc::channel();
        let keys = ['j', 'k', 'a'].map(KeyCode::Char);
        let keys = keys
            .into_iter()
            .chain([KeyCode::Down, KeyCode::Up, KeyCode::Enter]);
        for editable in [Some(false), Some(true), None] {
            for code in keys.clone() {
                app.snap = Some(routwatch::model::Snapshot {
                    dns: Some(routwatch::model::DnsInfo {
                        editable,
                        ..Default::default()
                    }),
                    ..Default::default()
                });
                (app.dns_preset, app.write, app.notice) = (1, WriteState::Idle, None);
                handle_key(&mut app, key(code), &tx);
                let untouched = app.dns_preset == 1 && matches!(app.write, WriteState::Idle);
                let hidden = editable == Some(false);
                assert_eq!(untouched, hidden, "{editable:?} {code:?}");
                let said = app.live_notice() == Some("this router hides its DNS setting");
                assert_eq!(said, hidden, "{editable:?} {code:?}");
            }
        }
        let _ = std::fs::remove_dir_all(&app.dns.root);
    }

    /// Type `name` on the DNS form's own line, then press button `b`:
    /// Measure, Set name only or Cancel.
    fn dns_form(app: &mut App, name: &str, b: usize) {
        let (tx, _rx) = std::sync::mpsc::channel();
        typed(app, "n");
        while !routwatch::viewers::form_typing(app) {
            handle_key(app, key(KeyCode::Down), &tx);
        }
        for _ in 0..260 {
            handle_key(app, key(KeyCode::Backspace), &tx);
        }
        typed(app, name);
        handle_key(app, key(KeyCode::Down), &tx);
        for _ in 0..b {
            handle_key(app, key(KeyCode::Right), &tx);
        }
        handle_key(app, key(KeyCode::Enter), &tx);
    }

    #[test]
    fn dns_tab_n_sets_the_name_of_this_session() {
        let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let mut app = dns_app(&socket, "name");
        dns_form(&mut app, "lab.example.", 1);
        assert_eq!(app.dns.name, "lab.example");
        assert!(app.form.is_none());
        dns_form(&mut app, "bad..name", 1);
        assert_eq!(
            app.dns.name, "lab.example",
            "a refused name changes nothing"
        );
        let err = app.form.as_ref().and_then(|f| f.error.clone()).unwrap();
        assert!(err.1.contains("test name"), "{err:?}");
        assert!(app.dns.seconds().is_none(), "a name does not start a run");
        let _ = std::fs::remove_dir_all(&app.dns.root);
    }

    /// `n` and the menu's two DNS rows open one form; Measure measures with
    /// the name it holds, and the form offers the session's names again.
    #[test]
    fn the_dns_form_measures_or_sets_the_name() {
        let (socket, _seen) = dns_responder();
        let mut app = dns_app(&socket, "form");
        let (tx, _rx) = std::sync::mpsc::channel();
        for k in ["m", "n"] {
            app.open_menu();
            let m = app.menu.as_mut().unwrap();
            m.sel = m
                .rows
                .iter()
                .position(|r| r.entry().is_some_and(|e| e.keys == k))
                .unwrap();
            handle_key(&mut app, key(KeyCode::Enter), &tx);
            let kind = app.form.as_ref().map(|f| f.kind);
            assert_eq!(kind, Some(routwatch::viewers::FormKind::DnsName), "{k}");
            handle_key(&mut app, key(KeyCode::Esc), &tx);
            assert!(app.form.is_none() && app.dns.seconds().is_none(), "{k}");
        }
        assert_eq!(app.dns.name, routwatch::network::dns::DNS_TEST_NAME);
        dns_form(&mut app, "lab.example", 1);
        dns_form(&mut app, "two.example", 0);
        assert!(app.form.is_none() && app.dns.seconds().is_some());
        assert_eq!(app.dns.name, "two.example");
        typed(&mut app, "x");
        typed(&mut app, "n");
        let f = app.form.clone().unwrap();
        let routwatch::viewers::FormField::Pick { options, .. } = &f.fields[0] else {
            panic!("{f:?}")
        };
        assert_eq!(options, &["example.com", "two.example", "lab.example"]);
        assert_eq!(f.text(0), Some("two.example"));
        // The count the explanation and the key's own text give is the
        // engine's.
        let n = routwatch::network::dns::MAX_QUERIES;
        let m = routwatch::keys::KEY_TABLE
            .iter()
            .find(|e| e.short == "measure DNS");
        assert!(m.unwrap().full.contains(&format!("at most {n} queries")));
        let _ = std::fs::remove_dir_all(&app.dns.root);
    }

    /// A refused Measure says why inside the form and leaves the name, the
    /// session's names and the run as they were.
    #[test]
    fn a_refused_dns_form_keeps_the_name() {
        let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let mut app = dns_app(&socket, "refused");
        let (tx, _rx) = std::sync::mpsc::channel();
        type Setup = fn(&mut App);
        let cases: [(Setup, &str); 3] = [
            (|a| a.speed_running = true, "speed test"),
            (|a| a.net.preview = true, "preview"),
            (|a| a.dns.start().unwrap(), "already running"),
        ];
        for (setup, why) in cases {
            setup(&mut app);
            let running = app.dns.seconds().is_some();
            dns_form(&mut app, "new.example", 0);
            let err = app.form.as_ref().and_then(|f| f.error.clone());
            assert!(err.is_some_and(|e| e.1.contains(why)), "{why}");
            assert_eq!(app.dns.name, routwatch::network::dns::DNS_TEST_NAME);
            assert_eq!(app.dns.seconds().is_some(), running, "{why}");
            handle_key(&mut app, key(KeyCode::Esc), &tx);
            assert!(app.form.is_none());
            (app.speed_running, app.net.preview) = (false, false);
            app.dns.stop();
        }
        assert!(app.dns.recent.is_empty(), "{:?}", app.dns.recent);
        let _ = std::fs::remove_dir_all(&app.dns.root);
    }

    /// The logout has a wait of its own, and no query may leave during it.
    #[test]
    fn dns_tab_run_ends_before_the_worker_is_told_to_stop() {
        let src = include_str!("main.rs");
        let tail = &src[src.find("fn run_tui(").unwrap()..];
        let stop = tail.find("app.dns.stop();").expect("the run is stopped");
        assert!(stop < tail.find("WorkerCmd::Stop(ack_tx)").unwrap());
    }

    /// A replay session has no worker to send to, and its keys must not open a
    /// write either: every key the replay loop hands on, on every tab, leaves
    /// the write state idle.
    #[test]
    fn no_replay_key_starts_a_write() {
        let mut keys: Vec<KeyCode> = (' '..='~').map(KeyCode::Char).collect();
        keys.extend([
            KeyCode::Enter,
            KeyCode::Backspace,
            KeyCode::Up,
            KeyCode::Down,
            KeyCode::Left,
            KeyCode::Right,
            KeyCode::PageUp,
            KeyCode::PageDown,
        ]);
        for tab in Tab::ALL {
            let mut app = bare_app();
            app.allow_write = true;
            app.select_tab(tab);
            for code in &keys {
                super::network_key(&mut app, *code);
                assert!(
                    matches!(app.write, WriteState::Idle),
                    "{tab:?} {code:?} opened a write in replay"
                );
                assert!(
                    app.undo_staged.is_none(),
                    "{tab:?} {code:?} staged a revert"
                );
            }
        }
    }

    #[test]
    fn a_failed_write_leaves_u_with_nothing_to_send() {
        use routwatch::app::UndoPoint;
        use routwatch::write::WriteState;
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = App::new(
            routwatch::theme::by_name("dark"),
            routwatch::theme::GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.select_tab(Tab::Bands);
        app.bands_supported = vec![1, 3, 5];
        app.bands_selected = vec![1];
        app.undo_full = Some(UndoPoint {
            net_mode: "00".into(),
            bands: vec![1, 3],
            mask: "80000009".into(),
            option: None,
        });
        app.settle_write(WriteState::Failed {
            intent: app.band_intent(),
            err: "router refused".into(),
        });

        handle_key(&mut app, key(KeyCode::Char('u')), &tx);
        assert!(
            rx.try_recv().is_err(),
            "a failed write offers no revert to send"
        );
    }

    #[test]
    fn the_refresh_keys_work_without_the_settings_overlay() {
        use super::WorkerCmd;
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = App::new(
            routwatch::theme::by_name("dark"),
            routwatch::theme::GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );

        handle_key(&mut app, key(KeyCode::Char('[')), &tx);
        assert_eq!(app.refresh_ms, 1500, "`[` must shorten the period");
        assert!(
            matches!(rx.try_recv(), Ok(WorkerCmd::SetInterval(1500))),
            "the worker was not told about the new period"
        );

        handle_key(&mut app, key(KeyCode::Char(']')), &tx);
        assert_eq!(app.refresh_ms, 2000);
        assert!(matches!(rx.try_recv(), Ok(WorkerCmd::SetInterval(2000))));
    }

    #[test]
    fn completion_lists_exactly_the_cli_surface() {
        use clap::CommandFactory;
        let names: Vec<String> = <super::Cli as CommandFactory>::command()
            .get_subcommands()
            .map(|c| c.get_name().to_string())
            .collect();
        for name in &names {
            assert!(
                routwatch::completion::SUBCOMMANDS.contains(&name.as_str()),
                "completion is missing subcommand {name}"
            );
        }
        for sub in routwatch::completion::SUBCOMMANDS {
            assert!(
                names.contains(&(*sub).to_string()),
                "no such subcommand {sub}"
            );
        }
        for flag in ["--redact", "--report-identity", "--generate-config"] {
            assert!(
                routwatch::completion::GLOBAL_FLAGS.contains(&flag),
                "completion is missing {flag}"
            );
        }
    }

    #[test]
    fn shift_s_opens_settings_on_the_clients_tab() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut app = App::new(
            routwatch::theme::by_name("dark"),
            routwatch::theme::GraphStyle::Braille,
            View::Full,
            100,
            2000,
        );
        app.tab = Tab::Clients;
        handle_key(
            &mut app,
            KeyEvent::new(KeyCode::Char('S'), KeyModifiers::SHIFT),
            &tx,
        );
        assert!(app.settings_open, "Shift+S must open settings, not sort");
    }

    /// The list the help advertises and the list `Tab::parse` accepts must be
    /// the same list, every section in `Tab::ALL` included.
    #[test]
    fn the_tab_help_names_every_section_it_accepts() {
        let listed: Vec<&str> = TAB_HELP
            .split_once(": ")
            .expect("tab help keeps its `Start on a tab: …` shape")
            .1
            .split(", ")
            .collect();

        for tab in Tab::ALL {
            let name = tab.title().to_lowercase();
            assert!(
                listed.contains(&name.as_str()),
                "--tab help never names {name:?}: {TAB_HELP}"
            );
            assert!(
                Tab::parse(&name).is_some(),
                "Tab::parse rejects its own title {name:?}"
            );
        }
        for word in &listed {
            assert!(
                Tab::ALL
                    .iter()
                    .any(|t| t.title().eq_ignore_ascii_case(word)),
                "--tab help advertises {word:?}, which is not a tab"
            );
        }
        assert_eq!(
            listed.len(),
            Tab::ALL.len(),
            "the list repeats or misses one"
        );
    }

    #[test]
    fn the_guard_restores_once_on_drop() {
        use std::cell::Cell;
        use std::rc::Rc;
        let hits = Rc::new(Cell::new(0));
        let h = hits.clone();
        {
            let _g = RestoreOnDrop(Some(move || h.set(h.get() + 1)));
        }
        assert_eq!(hits.get(), 1);
    }

    #[test]
    fn letters_collapse_to_lowercase_and_nothing_else_moves() {
        assert_eq!(normalise_key(KeyCode::Char('V')), KeyCode::Char('v'));
        assert_eq!(normalise_key(KeyCode::Char('L')), KeyCode::Char('l'));
        assert_eq!(normalise_key(KeyCode::Char('D')), KeyCode::Char('d'));
        assert_eq!(normalise_key(KeyCode::Char('v')), KeyCode::Char('v'));

        // digits, punctuation and navigation keys are untouched
        assert_eq!(normalise_key(KeyCode::Char('9')), KeyCode::Char('9'));
        assert_eq!(normalise_key(KeyCode::Char(',')), KeyCode::Char(','));
        assert_eq!(normalise_key(KeyCode::Char('?')), KeyCode::Char('?'));
        assert_eq!(normalise_key(KeyCode::Enter), KeyCode::Enter);
        assert_eq!(normalise_key(KeyCode::Tab), KeyCode::Tab);
        assert_eq!(normalise_key(KeyCode::Down), KeyCode::Down);

        // the normalised form is what the tab lookup sees, so digits still map
        assert!(tab_from_key('9').is_some());
    }

    #[test]
    fn shift_t_on_network_asks_before_spending_data() {
        let (tx, _rx) = channel();
        let mut app = bare_app();
        app.select_tab(Tab::Network);
        app.net.page = 2;
        let before = app.theme.id.clone();
        handle_key(
            &mut app,
            KeyEvent::new(KeyCode::Char('t'), KeyModifiers::SHIFT),
            &tx,
        );
        assert!(app.speed_confirm, "T must ask first");
        assert_eq!(app.theme.id, before, "T must not be read as the theme key");
        assert!(app.input.is_none());
    }

    #[test]
    fn shift_t_outside_network_still_cycles_the_theme() {
        let (tx, _rx) = channel();
        let mut app = bare_app();
        let before = app.theme.id.clone();
        handle_key(
            &mut app,
            KeyEvent::new(KeyCode::Char('t'), KeyModifiers::SHIFT),
            &tx,
        );
        assert_ne!(app.theme.id, before);
    }

    #[test]
    fn escape_during_a_test_asks_the_thread_to_stop_and_sends_nothing_else() {
        let (tx, rx) = channel();
        let mut app = bare_app();
        app.select_tab(Tab::Network);
        app.start_speed_test();
        handle_key(&mut app, key(KeyCode::Esc), &tx);
        assert!(app.speed_cancel.load(Ordering::Relaxed));
        assert!(
            app.speed_running,
            "the panel waits for the thread's last event"
        );
        assert!(
            rx.try_recv().is_err(),
            "cancelling is a flag, not a command"
        );
    }

    #[test]
    fn escape_with_a_modal_open_closes_the_modal_not_the_test() {
        // The cancel arm sits after every overlay, so an open modal keeps its Esc.
        let (tx, _rx) = channel();
        let mut app = bare_app();
        app.select_tab(Tab::Network);
        app.start_speed_test();
        app.reset_confirm = true;
        handle_key(&mut app, key(KeyCode::Esc), &tx);
        assert!(!app.reset_confirm, "the modal took the key");
        assert!(
            !app.speed_cancel.load(Ordering::Relaxed),
            "the test was not cancelled"
        );
    }

    #[test]
    fn enter_in_the_confirm_modal_sends_one_speed_command() {
        let (tx, rx) = channel();
        let mut app = bare_app();
        app.select_tab(Tab::Network);
        app.begin_speed_test();
        handle_key(&mut app, key(KeyCode::Enter), &tx);
        assert!(!app.speed_confirm);
        assert!(app.speed_running);
        match rx.try_recv() {
            Ok(WorkerCmd::SpeedTest(cfg, host, id, _)) => {
                assert_eq!(id, app.speed_run);
                assert_eq!(cfg.max_mb, app.speed_cfg.max_mb);
                assert_eq!(host, app.speed_cfg.ping_host, "the host the run pings");
            }
            other => panic!("expected one SpeedTest command, got {other:?}"),
        }
    }
}

#[cfg(test)]
mod cli_tests {
    use super::{build_app, Cli};
    use clap::Parser;

    #[test]
    fn preview_usage_never_reads_the_real_ledger_with_a_fixture() {
        use std::path::Path;
        let snap = Path::new("fixtures/sample-snapshot.json");
        let ledger = Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/fixtures/sample-usage.json"
        ));
        let empty = super::preview_usage(Some(snap), None).expect("a fixture alone");
        assert_eq!(empty, routwatch::usage::Usage::default());
        let loaded = super::preview_usage(Some(snap), Some(ledger)).expect("both");
        assert!(!loaded.days.is_empty(), "the usage fixture is the ledger");
        match super::preview_usage(None, Some(ledger)) {
            Err(super::ApiError::Config(m)) => {
                assert!(m.contains("--usage-fixture needs --fixture"), "{m}")
            }
            other => panic!("refused before any connect: {other:?}"),
        }
        match super::preview_usage(Some(snap), Some(Path::new("/nonexistent/usage.json"))) {
            Err(super::ApiError::Config(m)) => {
                assert!(m.contains("/nonexistent/usage.json"), "{m}")
            }
            other => panic!("a missing usage fixture is an error: {other:?}"),
        }
    }

    #[test]
    fn dns_measure_takes_the_router_from_a_config_file() {
        use super::router_to_ask;
        let router = "192.168.8.1".parse().unwrap();
        assert_eq!(router_to_ask(true, "192.168.8.1"), Ok(router));
        assert_eq!(router_to_ask(true, "192.168.8.1:8080"), Ok(router));
        assert_eq!(
            router_to_ask(true, "homerouter.cpe"),
            Err("the configured router is not an address")
        );
        assert_eq!(
            router_to_ask(false, "192.168.8.1"),
            Err("no config file names a router")
        );
    }

    /// The tab and the command judge with one function: the same server gives
    /// both the same verdict.
    #[test]
    fn dns_measure_and_the_tab_agree() {
        let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let server = socket.try_clone().unwrap();
        std::thread::spawn(move || {
            let mut buf = [0u8; 600];
            while let Ok((n, from)) = server.recv_from(&mut buf) {
                // Every name is denied, the test name too.
                buf[2..4].copy_from_slice(&[0x81, 0x83]);
                let _ = server.send_to(&buf[..n], from);
            }
        });
        let root = std::env::temp_dir().join(format!("routwatch-agree-{}", std::process::id()));
        std::fs::create_dir_all(root.join("etc")).unwrap();
        std::fs::write(root.join("etc/resolv.conf"), "nameserver 127.0.0.1\n").unwrap();
        let port = socket.local_addr().unwrap().port();
        let mut app = routwatch::app::App::new(
            routwatch::theme::by_name("dark"),
            routwatch::theme::GraphStyle::Braille,
            routwatch::app::View::Full,
            100,
            2000,
        );
        app.select_tab(routwatch::app::Tab::Dns);
        app.dns.root = root.clone();
        app.dns.port = port;
        app.dns.gate = routwatch::network::probe::ProbeSupervisor::new(1);
        app.begin_dns_measure();
        while !app.drain_dns() {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let plan = routwatch::network::dns::DnsPlanRun::new(
            routwatch::network::dns::resolvers_from(&root, None),
            Err("none"),
            "example.com",
            port,
        )
        .unwrap();
        let _ = std::fs::remove_dir_all(&root);
        let (json, _) = super::measure_dns_cmd(&plan, &app.dns.gate, true, true).unwrap();
        let said: serde_json::Value = serde_json::from_str(&json).unwrap();
        let (report, _) = app.dns.report.as_ref().unwrap();
        let tab = serde_json::to_value(&report.verdict).unwrap();
        for field in ["verdict", "confidence", "reason", "network"] {
            assert_eq!(said["verdict"][field], tab[field], "{field}");
        }
        assert_eq!(tab["verdict"], "name_missing");
        assert_eq!(tab["confidence"], "low");
        let frame = routwatch::ui::render_to_string(&app, 120, 34);
        let line = "the test name does not exist here";
        assert!(frame.contains("the test name does not"), "{frame}");
        assert!(report
            .text()
            .starts_with(&format!("verdict        {line} · LOW")));
    }

    /// The files, the run and the output together, against a loopback server.
    #[test]
    fn dns_measure_prints_the_report_and_says_who_answered() {
        use routwatch::network::dns::{resolvers_from, DnsPlanRun};
        let root = std::env::temp_dir().join(format!("routwatch-measure-{}", std::process::id()));
        std::fs::create_dir_all(root.join("etc")).unwrap();
        std::fs::write(root.join("etc/resolv.conf"), "nameserver 127.0.0.1\n").unwrap();
        let router = super::router_to_ask(true, "127.0.0.1");
        let list = resolvers_from(&root, router.ok());
        let _ = std::fs::remove_dir_all(&root);

        let server = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let mut buf = [0u8; 600];
            while let Ok((n, from)) = server.recv_from(&mut buf) {
                // The question sent back as a reply without a record.
                buf[2..4].copy_from_slice(&[0x81, 0x80]);
                let _ = server.send_to(&buf[..n], from);
            }
        });
        let plan = |port| {
            let mut p = DnsPlanRun::new(list.clone(), router, "example.com", port).unwrap();
            p.gap = std::time::Duration::from_millis(1);
            p
        };
        let gate = routwatch::network::probe::ProbeSupervisor::new(1);
        let run =
            |port, json, redact| super::measure_dns_cmd(&plan(port), &gate, json, redact).unwrap();

        let (json, answered) = run(port, true, false);
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert!(answered);
        assert_eq!(v["v"], 1);
        assert_eq!(v["verdict"]["verdict"], "figures_only");
        assert_eq!(v["verdict"]["network"]["state"], "none");
        assert_eq!(v["resolvers"]["servers"][0]["address"], "127.0.0.1");
        assert_eq!(v["resolvers"]["servers"][0]["kind"], "local");
        assert_eq!(v["warm_up"]["outcome"], "reply");
        assert_eq!(v["repeated"]["answers"], 10);
        assert!(v["repeated"]["stats"]["median_ms"].is_number());
        assert_eq!(v["router_skipped"], "the router is the resolver in use");

        for json in [true, false] {
            let (text, answered) = run(port, json, true);
            assert!(answered);
            for word in ["127.0.0.1", "example"] {
                assert!(!text.contains(word), "{word} in {text}");
            }
            assert!(
                text.contains("(address 1)") && text.contains("(name)"),
                "{text}"
            );
        }

        // Port 1 has no listener: the report still prints, with the failure in it.
        let (text, answered) = run(1, false, false);
        assert!(!answered);
        assert!(text.contains("0 of 10 answered, 10 port closed"), "{text}");
    }

    /// `sms list` and `sms read` print through these two functions, so the
    /// mask is proven here without a router: under `--redact` no sender or body
    /// reaches either format, and without it the output is what the device sent.
    /// `replay --json --redact` masks the whole recording with one
    /// numbering: a device keeps its stand-in in every frame.
    #[test]
    fn a_redacted_replay_keeps_each_device_s_stand_in() {
        use routwatch::model::{Client, Snapshot};
        let client = |mac: &str| Client {
            mac: Some(mac.into()),
            ip: Some(format!("192.0.2.{}", mac.len())),
            ..Default::default()
        };
        let first = Snapshot {
            clients: vec![client("02:7a:00:00:00:01"), client("02:7a:00:00:00:02")],
            ..Default::default()
        };
        let mut second = first.clone();
        second.clients.reverse();
        let frames = super::redacted_frames(vec![
            super::record::RecordFrame::new(1, first),
            super::record::RecordFrame::new(2, second),
        ]);
        let macs = |i: usize| -> Vec<String> {
            frames[i]
                .snapshot
                .clients
                .iter()
                .map(|c| c.mac.clone().unwrap())
                .collect()
        };
        assert_eq!(macs(0), ["(mac 1)", "(mac 2)"]);
        assert_eq!(macs(1), ["(mac 2)", "(mac 1)"]);
    }

    #[test]
    fn sms_commands_honour_redact_in_text_and_json() {
        use routwatch::model::SmsMessage;
        let rows = vec![
            SmsMessage {
                index: Some("40001".into()),
                phone: Some("+99977755511".into()),
                content: Some("qzbodysecret مرحبا".into()),
                date: Some("2026-12-01 10:00:00".into()),
                unread: true,
            },
            SmsMessage {
                index: Some("40002".into()),
                phone: Some("+99977755511".into()),
                content: Some("qzbodysecret two".into()),
                date: Some("2026-12-02 10:00:00".into()),
                unread: false,
            },
        ];
        for json in [false, true] {
            let plain = super::sms_list_text("inbox", 1, &rows, json, false)
                + &super::sms_read_text(&rows[0], json, false);
            assert!(plain.contains("+99977755511"), "{plain}");
            assert!(plain.contains("qzbodysecret مرحبا"), "{plain}");
            let masked = super::sms_list_text("inbox", 1, &rows, json, true)
                + &super::sms_read_text(&rows[0], json, true);
            for raw in ["+99977755511", "qzbodysecret"] {
                assert!(
                    !masked.contains(raw),
                    "{raw} leaked (json {json}): {masked}"
                );
            }
            assert!(masked.contains("(sender 1)"), "{masked}");
            assert!(masked.contains("(hidden)"), "{masked}");
            assert!(masked.contains("40002"), "the index stays: {masked}");
            assert!(!masked.contains("(sender 2)"), "one sender, one stand-in");
        }
    }

    /// A config path that never exists, so a test that builds an `App` reads
    /// the defaults and never the config file of the machine running it.
    const NO_CONFIG: &str = "/nonexistent-routwatch-bin-test/config.toml";

    /// `network_glyphs` reaches the App the live TUI and `preview` draw, as it
    /// reaches the one `replay` draws: the file's value, `portable` without the
    /// key, and an error for a value the key does not know.
    #[test]
    fn the_live_tui_and_preview_read_network_glyphs() {
        use routwatch::ui::plot::Glyphs;
        let dir = std::env::temp_dir().join(format!("rw-bin-glyphs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("scratch dir");
        let path = dir.join("config.toml");
        let cfg = routwatch::config::Config::default();
        let build = |body: &str| {
            std::fs::write(&path, body).expect("write config");
            let cli = Cli::parse_from(["routwatch", "--config", path.to_str().expect("utf-8")]);
            let live = build_app(&cli, &cfg).map(|app| app.net.glyphs);
            let replay = super::UiOpts {
                theme: None,
                view: None,
                graph: None,
                tab: None,
                config_path: Some(path.clone()),
            }
            .build(&cfg)
            .map(|app| app.net.glyphs);
            (live, replay)
        };
        let (live, replay) = build("[app]\nnetwork_glyphs = \"enhanced\"\n");
        assert_eq!(
            live.ok(),
            Some(Glyphs::Enhanced),
            "the live TUI and preview"
        );
        assert_eq!(replay.ok(), Some(Glyphs::Enhanced), "replay");
        let (live, replay) = build("[app]\n");
        assert_eq!(live.ok(), Some(Glyphs::Portable));
        assert_eq!(replay.ok(), Some(Glyphs::Portable));
        let (live, replay) = build("[app]\nnetwork_glyphs = \"slanted\"\n");
        assert!(
            matches!(live, Err(super::ApiError::Config(_))),
            "{:?}",
            live.err()
        );
        assert!(
            matches!(replay, Err(super::ApiError::Config(_))),
            "{:?}",
            replay.err()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_legacy_cli_value_is_accepted_and_normalised_without_touching_stdout() {
        let cfg = routwatch::config::Config::default();
        let cli = Cli::parse_from(["routwatch", "--config", NO_CONFIG, "--graph", "dots"]);
        let app = build_app(&cli, &cfg).expect("a retired value is not a usage error");
        assert_eq!(
            app.graph,
            routwatch::theme::GraphStyle::Braille,
            "a retired flag value draws braille"
        );
        let entry = app
            .event_log
            .front()
            .expect("the events log carries one line");
        assert_eq!(entry.level, routwatch::app::LogLevel::Warn);
        assert!(
            entry.msg.contains("retired"),
            "names the removal: {}",
            entry.msg
        );
        assert!(
            app.live_notice().is_none(),
            "the status bar keeps the key hints: {:?}",
            app.live_notice()
        );
    }

    #[test]
    fn the_tui_write_gate_follows_the_flag_and_stays_off_without_it() {
        let cfg = routwatch::config::Config::default();
        let off = Cli::parse_from(["routwatch", "--config", NO_CONFIG, "--tab", "sms"]);
        let app = build_app(&off, &cfg).expect("the default frame builds");
        assert!(
            !app.allow_write,
            "writes must stay off when the flag is absent"
        );

        let on = Cli::parse_from([
            "routwatch",
            "--config",
            NO_CONFIG,
            "--allow-write",
            "--tab",
            "sms",
        ]);
        let app = build_app(&on, &cfg).expect("the gated frame builds");
        assert!(
            app.allow_write,
            "--allow-write must reach the app gate every TUI write passes"
        );
    }

    /// `--view` promises a list and its usage error repeats it, so both must
    /// name every view `View::parse` answers to and nothing else.
    #[test]
    fn the_view_help_names_every_view_it_accepts() {
        use clap::CommandFactory;
        use routwatch::app::View;

        let cmd = Cli::command();
        let help = cmd
            .get_arguments()
            .find(|a| a.get_id() == "view")
            .and_then(|a| a.get_help())
            .expect("--view carries a help line")
            .to_string();
        let listed: Vec<&str> = help
            .split_once(": ")
            .expect("the view help keeps its `View: <names>` shape")
            .1
            .split(", ")
            .collect();
        for view in View::ALL {
            assert!(
                listed.contains(&view.name()),
                "--view help never names {:?}: {help}",
                view.name()
            );
        }
        for word in &listed {
            assert!(
                View::parse(word).is_some(),
                "--view help advertises {word:?}, which is not a view"
            );
        }
        assert_eq!(
            listed.len(),
            View::ALL.len(),
            "the list repeats or misses one"
        );

        let cfg = routwatch::config::Config::default();
        let cli = Cli::parse_from(["routwatch", "--config", NO_CONFIG, "--view", "bogus"]);
        match build_app(&cli, &cfg) {
            Err(super::ApiError::Usage(msg)) => {
                for view in View::ALL {
                    assert!(
                        msg.contains(view.name()),
                        "the usage error hides {:?}: {msg}",
                        view.name()
                    );
                }
            }
            Err(other) => panic!("an unknown view is a usage error: {other:?}"),
            Ok(_) => panic!("an unknown view is refused"),
        }
    }
}

#[cfg(test)]
#[path = "key_layers_tests.rs"]
mod key_layers;

#[cfg(test)]
#[path = "help_steps_tests.rs"]
mod help_steps;
