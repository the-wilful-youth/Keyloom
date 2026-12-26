//! keyloom: short-lived snippet management CLI (port of `macos/Sources/KeyloomCLI`). Opens the database, runs one
//! command, notifies the agent, exits. Same commands, options, output and exit codes as the Mac CLI; differences are
//! the Linux paths, systemd for `keyloom agent`, and the agent socket where macOS uses Darwin notifications.

/// `println!` that never panics: a closed stdout (`keyloom list | grep -q x`) only ends the output. Rust ignores
/// SIGPIPE, where the Swift CLI would just be killed by it; the command's result and exit code stay the same.
macro_rules! say {
    ($($t:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stdout(), $($t)*);
    }};
}

mod agent;
mod args;
mod commands;
mod sync;

use keyloom_storage::{StoreError, TestIsolation};

/// The package version (the Mac CLI reports its Keyloom.app's version).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitCode {
    Ok = 0,
    Error = 1,
    Usage = 2,
    NotFound = 3,
    Invalid = 4,
    Storage = 5,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub code: ExitCode,
    pub message: String,
}

impl Failure {
    pub fn new(code: ExitCode, message: impl Into<String>) -> Self {
        Failure {
            code,
            message: message.into(),
        }
    }
}

impl From<StoreError> for Failure {
    fn from(e: StoreError) -> Self {
        store_failure(&e)
    }
}

pub type CliResult<T = ()> = Result<T, Failure>;

pub fn store_failure(e: &StoreError) -> Failure {
    match e {
        StoreError::NotFound(_) => Failure::new(ExitCode::NotFound, e.to_string()),
        StoreError::Conflict(_) | StoreError::Invalid(_) => {
            Failure::new(ExitCode::Invalid, e.to_string())
        }
        StoreError::Corrupt(_) => Failure::new(
            ExitCode::Storage,
            format!("{e}\nRun `keyloom doctor --repair` to recover readable snippets."),
        ),
        // SQLITE_READONLY*: e.g. a hot journal a read-only open can't roll back.
        StoreError::Sqlite { code, .. } if code & 0xFF == 8 => Failure::new(
            ExitCode::Storage,
            format!(
                "{e}\nA previous change was interrupted; run any change (or open Keyloom) to recover it first."
            ),
        ),
        StoreError::NewerSchema { .. } | StoreError::Sqlite { .. } => {
            Failure::new(ExitCode::Storage, e.to_string())
        }
    }
}

pub fn help() -> String {
    format!(
        r#"keyloom {VERSION} — manage Keyloom snippets

USAGE: keyloom <command> [arguments]

COMMANDS
  add --shortcut S (--content TEXT | --content-file PATH | --content -) [--name N]
      [--description D] [--folder F] [--trigger immediate|delimiter] [--disabled] [--template]
  list [--folder F]                 List snippets
  show <ref>                        Show one snippet (ref = shortcut, id or id prefix)
  edit <ref> [--shortcut S] [--content… ] [--name N] [--description D] [--folder F] [--trigger T]
      [--template | --plain]            (templates: see the user guide; --folder "" unfiles)
  delete <ref>                      Delete (the content is erased; not undoable)
  enable <ref>… | disable <ref>…
  search <text>                     Case-insensitive search in all text fields
  move <ref> <folder> | move <ref> --unfiled
  folder list | add NAME | rename NAME NEW | delete NAME
                                    Deleting a folder keeps its snippets (they become unfiled)
  var list | set NAME VALUE [--synced|--no-synced] [--sensitive|--no-sensitive] | unset NAME
                                    Template variables ({{var:NAME}}). VALUE - reads it from standard input
                                    (keeps secrets out of shell history). Flags left out keep their value;
                                    sensitive variables stay out of exports and backups unless named
  counter list | set NAME VALUE | reset NAME
                                    Template counters; the next use inserts VALUE + 1
  template check <ref> | template check --file PATH
                                    Compile a template; errors show line and column; lists form fields
  exclude list | add APP_ID [NAME] | remove APP_ID
                                    Apps in which snippets never expand (Wayland app id or X11 WM_CLASS,
                                    e.g. org.gnome.Terminal)
  import [--format auto|keyloom|csv|tsv|espanso|macos|textblaze] [--dry-run] [--skip-invalid]
      [--include-variables] [--include-counters] FILE
                                    All-or-nothing import with warnings (see the user guide). Records that
                                    can't be imported fail the import unless --skip-invalid is given.
                                    Variables/counters in Keyloom archives are imported only when asked
  export [--format keyloom|csv] [FILE] [--snippets REF…] [--variables NAME…] [--counters]
                                    Export snippets (all by default; stdout if no file). Put FILE before
                                    the lists. Variables are exported only when named, counters when asked.
                                    CSV is exact: spreadsheet apps may run cells starting with = + - @
                                    as formulas, so don't open CSV from untrusted sources in one
  backup FILE [--include-sensitive] Consistent copy of the database (0600; FILE must not exist).
                                    Sensitive variables are left out unless --include-sensitive
  restore FILE [--yes]              Replace the database with a backup (validated first; the current
                                    database is kept as .before-restore-<time>). Stop the agent first
  sync status | setup FOLDER [--name N] | join FOLDER [--name N] | now | conflicts
     | resolve ID keep-local|keep-remote|keep-both | devices | remove-device ID
     | change-password | unlock | disable [--forget-key]
                                    Experimental encrypted folder sync (see the user guide). The sync
                                    password is read from a prompt, or one line on standard input; never
                                    from an argument. Google Drive and OneDrive sync run in the Keyloom app
  status                            Database and agent status
  doctor [--repair]                 Check database health; --repair recovers a corrupt database
  reload [--wait [seconds]]         Ask the running agent to reload (and wait for it)
  agent status|start|stop|restart|enable|disable|uninstall
                                    Agent control (systemd user service keyloom-agent). enable/disable =
                                    start at login; uninstall stops it and turns off start at login (the
                                    service itself belongs to the installed package)
  help | version

  --content - reads the content from standard input (use for multiline text).
  In --content TEXT, \n is a newline, \t a tab and \\ a backslash (C:\\new types C:\new); any
  other backslash is kept as typed.
  Database: ~/.local/share/keyloom/keyloom.db ($XDG_DATA_HOME; override with KEYLOOM_DB, or move every
  Keyloom file with KEYLOOM_HOME).

EXIT CODES
  0 ok, 1 error, 2 usage, 3 not found, 4 invalid/conflict, 5 storage/corruption"#
    )
}

fn run(argv: &[String]) -> CliResult {
    let rest = if argv.len() > 2 { &argv[2..] } else { &[] };
    if rest.iter().any(|a| a == "--help" || a == "-h") {
        say!("{}", help());
        return Ok(());
    }
    let command = argv.get(1).map(String::as_str).unwrap_or("help");
    match command {
        "add" => commands::add(rest),
        "list" | "ls" => commands::list(rest),
        "show" => commands::show(rest),
        "edit" => commands::edit(rest),
        "delete" | "rm" => commands::delete(rest),
        "enable" => commands::set_enabled(rest, true),
        "disable" => commands::set_enabled(rest, false),
        "search" => commands::search(rest),
        "import" => commands::import_file(rest),
        "export" => commands::export_file(rest),
        "status" => commands::status(rest),
        "doctor" => commands::doctor(rest),
        "reload" => commands::reload(rest),
        "agent" => agent::agent_command(
            rest,
            &keyloom_service::AgentService::system(),
            agent::isolated(),
            &mut std::io::stdout(),
        ),
        "folder" | "folders" => commands::folder(rest),
        "move" | "mv" => commands::move_snippet(rest),
        "var" | "vars" => commands::variable(rest),
        "counter" | "counters" => commands::counter(rest),
        "template" => commands::template(rest),
        "exclude" | "exclusions" => commands::exclude(rest),
        "backup" => commands::backup(rest),
        "restore" => commands::restore(rest),
        "sync" => sync::sync(rest),
        "help" | "--help" | "-h" => {
            say!("{}", help());
            Ok(())
        }
        "version" | "--version" => {
            say!("keyloom {VERSION}");
            Ok(())
        }
        other => Err(Failure::new(
            ExitCode::Usage,
            format!("unknown command {other}; see `keyloom help`"),
        )),
    }
}

fn main() {
    // Before anything opens a database: an invalid test-isolation marker stops the CLI (fail closed).
    TestIsolation::enforce("keyloom");
    let argv: Vec<String> = std::env::args().collect();
    let code = match run(&argv) {
        Ok(()) => ExitCode::Ok,
        Err(f) => {
            eprintln!("keyloom: {}", f.message);
            f.code
        }
    };
    std::process::exit(code as i32);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_errors_map_to_exit_codes() {
        let code = |e: StoreError| store_failure(&e).code;
        assert_eq!(code(StoreError::NotFound("x".into())), ExitCode::NotFound);
        assert_eq!(code(StoreError::Conflict("x".into())), ExitCode::Invalid);
        assert_eq!(code(StoreError::Invalid("x".into())), ExitCode::Invalid);
        assert_eq!(code(StoreError::Corrupt("x".into())), ExitCode::Storage);
        assert_eq!(
            code(StoreError::NewerSchema {
                found: 9,
                supported: 3
            }),
            ExitCode::Storage
        );
        let ro = store_failure(&StoreError::Sqlite {
            code: 8 | (5 << 8),
            message: "ro".into(),
        });
        assert_eq!(ro.code, ExitCode::Storage);
        assert!(ro.message.contains("A previous change was interrupted"));
        assert!(
            store_failure(&StoreError::Corrupt("bad".into()))
                .message
                .ends_with("Run `keyloom doctor --repair` to recover readable snippets.")
        );
    }

    #[test]
    fn help_mentions_the_formula_warning_and_exit_codes() {
        let h = help();
        assert!(h.starts_with(&format!("keyloom {VERSION} — manage Keyloom snippets")));
        assert!(h.contains("formulas"));
        assert!(h.contains("{var:NAME}"));
        assert!(h.contains(r"In --content TEXT, \n is a newline"));
        assert!(h.ends_with(
            "0 ok, 1 error, 2 usage, 3 not found, 4 invalid/conflict, 5 storage/corruption"
        ));
        assert!(!h.contains("Library/Application Support"));
    }

    #[test]
    fn unknown_command_is_a_usage_error() {
        let argv: Vec<String> = ["keyloom", "frobnicate"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let f = run(&argv).unwrap_err();
        assert_eq!(f.code, ExitCode::Usage);
        assert_eq!(f.message, "unknown command frobnicate; see `keyloom help`");
    }
}
