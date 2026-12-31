use std::ffi::OsString;
use std::process::ExitCode;

const ASSISTANTS: &str = if cfg!(windows) {
    "codex | claude"
} else {
    "codex | claude | antigravity"
};

const COMMANDS: &[(&str, &str)] = &[
    ("setup", "inspect --json [--language NAME] [--with-status] | apply --stdin --json [--managed] | --default"),
    ("init", "[--codex] [--claude] [--language NAME] [--test]"),
    ("voice", "list --json | library --stdin | download VOICE --accept-license | uninstall VOICE --yes --json | uninstall-app --yes [--keep-voices | --remove-voices] --json"),
    ("install", ASSISTANTS), ("uninstall", ASSISTANTS), ("start", "[--test]"), ("stop", ""), ("restart", "[--test]"),
    ("integrations", "get --json | patch --stdin --json"),
    ("audio", "devices --json"),
    ("storage","paths --json | migrate (--preview | --apply PROOF) | rollback (--preview | --apply PROOF)"),
    ("status", ""), ("queue", "status | clear"), ("doctor", "[--fix]"),
    #[cfg(windows)]
    ("config", "get | set | patch | schema | contract | defaults | profile | prefix"),
    #[cfg(all(unix, not(target_os = "macos")))]
    ("config", "get | set | patch | schema | contract | defaults | profile | prefix | recover-ownership (--check | --apply PROOF)"),
    #[cfg(target_os = "macos")]
    ("config", "get | set | patch | schema | contract | defaults | profile | prefix | recover-ownership (--check | --apply PROOF) | import-preferences (--preview | --stage PROOF)"),
    ("tts", "use PRESET | test [--text TEXT] | render --output NEW.wav [--text TEXT] | capabilities [PRESET]"),
    ("piper", "install | status | verify"), ("kokoro", "status | verify | download | configure | install-deps"),
    ("instructions", "print | doctor | install [TARGET] [--language NAME] [--style minimal|strict]"),
    ("emit", "--stdin | --line TEXT"), ("logs", "tail"), ("trace", "[--limit N] [--json]"),
    ("diagnostics", "snapshot | recover"), ("cleanup", "status | run"),
    #[cfg(unix)]
    ("maintenance", "status --json"),
    ("support-report", "[--output PATH]"), ("migrate-config", "(retired, use storage migrate --preview)"),
    ("update", "check | apply | install | configure"),
];

pub fn show(args: &[OsString]) -> Option<ExitCode> {
    let first = args.first()?.to_str()?;
    let name = if matches!(first, "-h" | "--help" | "help") {
        args.get(1).and_then(|s| s.to_str())
    } else if args.last().is_some_and(|v| v == "--help" || v == "-h") {
        Some(first)
    } else {
        return None;
    };
    match name {
        Some(name) => {
            let (_, usage) = COMMANDS.iter().find(|(cmd, _)| *cmd == name)?;
            println!("Usage: jarvis-line {name} {usage}");
        }
        None => {
            println!("Local voice notifications for Codex and Claude Code.\n\nUsage: jarvis-line COMMAND [OPTIONS]\n");
            for (cmd, usage) in COMMANDS {
                println!("  {cmd:<15} {usage}");
            }
            println!("\nQuick start: jarvis-line init --codex --language \"English\"");
        }
    }
    Some(ExitCode::SUCCESS)
}
