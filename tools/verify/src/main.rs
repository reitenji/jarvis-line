use anyhow::{bail, ensure, Context, Result};
use clap::{Parser, Subcommand};
use serde_json::{json, Value};
use std::{
    env, fs,
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, Instant},
};
use tempfile::{tempfile, TempDir};
use walkdir::WalkDir;

mod artifact;
mod models;
mod portable;
mod setup;
#[derive(Parser)]
#[command(about = "Exercise packaged Jarvis Line artifacts in disposable homes")]
struct Args {
    #[command(subcommand)]
    check: Check,
}
#[derive(Subcommand)]
enum Check {
    /// Compare an extracted desktop marketplace with the files shipped in this checkout.
    DesktopMarketplace {
        directory: PathBuf,
    },
    PortableCli {
        archive: PathBuf,
        #[arg(long)]
        verify_models: bool,
    },
    MacosSetup {
        cli: PathBuf,
        /// A separate preview bundle must reject stable app removal.
        #[arg(long)]
        preview: bool,
    },
    BundledSessions {
        cli: PathBuf,
    },
    MacosVoiceInstall {
        app: PathBuf,
        #[arg(long)]
        accept_licenses: bool,
    },
    NativeVoices {
        cli: PathBuf,
        #[arg(long)]
        kokoro_model: PathBuf,
        #[arg(long)]
        kokoro_voices: PathBuf,
        #[arg(long)]
        piper_model: PathBuf,
    },
    MacosArtifacts,
    #[command(hide = true)]
    InspectDmg {
        mount: PathBuf,
        plist: PathBuf,
    },
}

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
fn main() -> Result<()> {
    let check = Args::parse().check;
    if let Check::DesktopMarketplace { directory } = &check {
        return artifact::marketplace(directory);
    }
    if let Check::PortableCli {
        archive,
        verify_models,
    } = check
    {
        return portable::verify(&archive, verify_models);
    }
    ensure!(cfg!(target_os = "macos"), "this check requires macOS");
    match check {
        Check::PortableCli { .. } | Check::DesktopMarketplace { .. } => unreachable!(),
        Check::MacosSetup { cli, preview } => {
            let mut home = Home::new(&cli)?;
            home.system_path = true;
            setup::verify_bundle(&home, preview)
        }
        Check::InspectDmg { mount, plist } => artifact::inspect(&mount, &plist),
        Check::BundledSessions { cli } => setup::sessions(&Home::new(&cli)?),
        Check::MacosVoiceInstall {
            app,
            accept_licenses,
        } => {
            ensure!(accept_licenses, "requires explicit --accept-licenses");
            models::install(&app)
        }
        Check::NativeVoices {
            cli,
            kokoro_model,
            kokoro_voices,
            piper_model,
        } => models::native(
            &Home::new(&cli)?,
            &kokoro_model,
            &kokoro_voices,
            &piper_model,
        ),
        Check::MacosArtifacts => {
            let status = Command::new("/bin/bash")
                .arg(Path::new(ROOT).join("scripts/verify-macos-artifacts.sh"))
                .env("JARVIS_ARTIFACT_VERIFIER", env::current_exe()?)
                .status()?;
            ensure!(
                status.success(),
                "macOS artifact verification failed: {status}"
            );
            Ok(())
        }
    }
}

struct Home {
    cli: PathBuf,
    dir: TempDir,
    account: PathBuf,
    system_path: bool,
}
impl Home {
    fn new(cli: &Path) -> Result<Self> {
        let cli = cli
            .canonicalize()
            .with_context(|| format!("resolve {}", cli.display()))?;
        let dir = tempfile::Builder::new()
            .prefix("jarvis-verify-")
            .tempdir()?;
        let account = if cfg!(windows) {
            // Windows known folders follow the real account token, not HOME overrides.
            ensure!(
                env::var("GITHUB_ACTIONS").as_deref() == Ok("true")
                    && env::var("RUNNER_ENVIRONMENT").as_deref() == Ok("github-hosted"),
                "Windows integration requires a disposable GitHub-hosted Windows runner"
            );
            let path = PathBuf::from(env::var_os("USERPROFILE").context("missing USERPROFILE")?);
            ensure!(path.is_absolute() && path.is_dir(), "invalid USERPROFILE");
            path
        } else {
            dir.path().canonicalize()?
        };
        Ok(Self {
            cli,
            dir,
            account,
            system_path: false,
        })
    }
    fn path(&self) -> &Path {
        self.dir.path()
    }
    fn cmd(&self, executable: &Path) -> Command {
        let mut c = Command::new(executable);
        c.env_clear().current_dir(self.path());
        if cfg!(windows) {
            for k in [
                "USERPROFILE",
                "LOCALAPPDATA",
                "APPDATA",
                "HOMEDRIVE",
                "HOMEPATH",
                "PROGRAMDATA",
                "ALLUSERSPROFILE",
                "SYSTEMROOT",
                "WINDIR",
                "COMSPEC",
                "PATHEXT",
            ] {
                if let Some(v) = env::var_os(k) {
                    c.env(k, v);
                }
            }
        }
        c.env("HOME", &self.account)
            .env("CODEX_HOME", self.account.join(".codex"))
            .env(
                "PATH",
                if self.system_path {
                    "/usr/bin:/bin:/usr/sbin:/sbin"
                } else {
                    ""
                },
            )
            .env("TMPDIR", self.path())
            .env("TEMP", self.path())
            .env("TMP", self.path());
        c
    }
    fn call(&self, args: &[&str], data: Option<Value>) -> Result<(bool, String, String)> {
        let input = data.map(|x| x.to_string()).unwrap_or_default();
        let downloading = args.contains(&"--accept-license")
            || input.contains("accept_kokoro_license")
            || input.contains("accept_piper_license");
        capture(
            self.cmd(&self.cli).args(args),
            input.as_bytes(),
            if downloading { 700 } else { 90 },
        )
    }
    fn run(&self, args: &[&str], data: Option<Value>) -> Result<String> {
        let (ok, out, err) = self.call(args, data)?;
        ensure!(ok, "{args:?}: {err} {out}");
        Ok(out)
    }
    fn fail(&self, args: &[&str]) -> Result<String> {
        let (ok, out, err) = self.call(args, None)?;
        ensure!(!ok, "{args:?} unexpectedly succeeded: {out}");
        Ok(err)
    }
    fn json(&self, args: &[&str], data: Option<Value>) -> Result<Value> {
        Ok(serde_json::from_str(&self.run(args, data)?)?)
    }
    fn inspect(&self) -> Result<Value> {
        self.json(&["setup", "inspect", "--json"], None)
    }
    fn config(&self, data: Value) -> Result<()> {
        self.run(&["config", "patch"], Some(data))?;
        Ok(())
    }
    fn running(&self, work: impl FnOnce() -> Result<()>) -> Result<()> {
        let result = self.run(&["start"], None).and_then(|_| work());
        let stop = self.run(&["stop"], None);
        result?;
        stop?;
        Ok(())
    }
}

// File-backed stdio also avoids deadlocks from verbose or detached children.
fn capture(c: &mut Command, input: &[u8], seconds: u64) -> Result<(bool, String, String)> {
    let mut stdin = tempfile()?;
    stdin.write_all(input)?;
    stdin.rewind()?;
    let mut stdout = tempfile()?;
    let mut stderr = tempfile()?;
    let mut child = c
        .stdin(stdin)
        .stdout(stdout.try_clone()?)
        .stderr(stderr.try_clone()?)
        .spawn()
        .with_context(|| format!("launch {:?}", c.get_program()))?;
    let start = Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break s;
        }
        if start.elapsed().as_secs() >= seconds {
            let _ = child.kill();
            child.wait()?;
            bail!("timed out after {seconds}s: {:?}", c.get_args());
        }
        thread::sleep(Duration::from_millis(40));
    };
    let read = |f: &mut fs::File| -> Result<String> {
        f.rewind()?;
        let mut b = Vec::new();
        f.read_to_end(&mut b)?;
        Ok(String::from_utf8_lossy(&b).into_owned())
    };
    ensure!(
        status.code().is_some(),
        "child terminated by signal: {}",
        read(&mut stderr)?
    );
    Ok((status.success(), read(&mut stdout)?, read(&mut stderr)?))
}
fn until(label: &str, mut ready: impl FnMut() -> Result<bool>) -> Result<()> {
    let start = Instant::now();
    while !ready()? {
        ensure!(start.elapsed().as_secs() < 20, "{label}");
        thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}
fn optional(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(b) => Ok(Some(b)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}
fn deliveries(sink: &Path, expected: [&str; 2]) -> Result<()> {
    until("two deliveries did not reach the sink", || {
        Ok(optional(sink)?.is_some_and(|b| String::from_utf8_lossy(&b).lines().count() >= 2))
    })?;
    let text = fs::read_to_string(sink)?;
    let mut lines: Vec<_> = text.lines().collect();
    lines.sort_unstable();
    ensure!(lines == expected, "unexpected deliveries: {lines:?}");
    Ok(())
}
fn absent(root: &Path, name: &str) -> Result<()> {
    for entry in WalkDir::new(root) {
        ensure!(
            entry?.file_name() != name,
            "unexpected {name} under {}",
            root.display()
        );
    }
    Ok(())
}
fn plan() -> Value {
    json!({"version":1,"language":"English","tts":"system","speak_mode":"final_only","agent_target":"agents","instruction_scope":"global","start_runtime":false,"test_voice":false})
}
fn arg(p: &Path) -> Result<&str> {
    p.to_str().context("non-Unicode path")
}
