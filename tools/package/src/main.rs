use anyhow::{bail, ensure, Context, Result};
use clap::{Parser, Subcommand};
use flate2::{write::GzEncoder, Compression};
use serde_json::Value;
use std::{
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::Command,
};
use zip::{write::SimpleFileOptions, ZipWriter};

mod notices;
mod voice;

#[derive(Parser)]
struct Cli {
    #[command(subcommand)]
    command: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Build the portable archive on a supported Windows or Linux host.
    Package {
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// Collect crate and standard library notices from a fetched Cargo.lock.
    Notices { lock: PathBuf, dest: PathBuf },
    /// Copy the shared Codex marketplace into a desktop distribution.
    Marketplace { dest: PathBuf },
    /// Stage pinned portable speech dependencies without executing them.
    #[command(alias = "bundle-portable-voice-libs")]
    Bundle {
        #[arg(long)]
        target: String,
        #[arg(long)]
        output: PathBuf,
        #[arg(long)]
        cache: Option<PathBuf>,
    },
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Action::Package { output } => package(output),
        Action::Notices { lock, dest } => notices::collect(&lock, &dest),
        Action::Marketplace { dest } => marketplace(&dest),
        Action::Bundle {
            target,
            output,
            cache,
        } => voice::bundle(&target, &output, cache.as_deref()),
    }
}

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
}

fn write_json(path: &Path, value: &Value) -> Result<()> {
    let mut out = fs::File::create_new(path)?;
    serde_json::to_writer_pretty(&mut out, value)?;
    writeln!(out)?;
    Ok(())
}

fn marketplace(dest: &Path) -> Result<()> {
    for file in [
        ".agents/plugins/marketplace.json",
        "plugins/jarvis-line/plugin.json",
        "plugins/jarvis-line/hooks/hooks.json",
        "plugins/jarvis-line/hooks/dispatch.sh",
        "plugins/jarvis-line/hooks/dispatch.ps1",
        "plugins/jarvis-line/skills/setup/SKILL.md",
    ] {
        let path = dest.join(file);
        fs::create_dir_all(path.parent().context("missing marketplace directory")?)?;
        fs::copy(root().join(file), path).with_context(|| format!("packaging {file}"))?;
    }
    Ok(())
}

fn package(output: Option<PathBuf>) -> Result<()> {
    let target = format!("{}-{}", env::consts::OS, env::consts::ARCH);
    ensure!(
        matches!(
            target.as_str(),
            "linux-x86_64" | "linux-aarch64" | "windows-x86_64"
        ),
        "Use the macOS DMG build or a supported Windows/Linux host (found {target})."
    );
    let output = output.unwrap_or_else(|| root().join("dist"));
    fs::create_dir_all(&output)?;
    let tmp = tempfile::tempdir_in(&output)?;
    let name = format!("JarvisLine-{target}");
    let stage = tmp.path().join(&name);
    let native = root().join("native");
    let build = env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| native.join("target"));
    for args in [
        vec!["fetch"],
        vec!["build", "--release", "--bin", "jarvis-line"],
    ] {
        let mut cmd = Command::new("cargo");
        cmd.args(&args)
            .arg("--locked")
            .arg("--manifest-path")
            .arg(native.join("Cargo.toml"));
        if args[0] == "build" {
            cmd.arg("--target-dir").arg(&build);
        }
        ensure!(cmd.status()?.success(), "cargo {} failed", args[0]);
    }
    fs::create_dir_all(stage.join("bin"))?;
    let exe = format!("jarvis-line{}", env::consts::EXE_SUFFIX);
    fs::copy(
        build.join("release").join(&exe),
        stage.join("bin").join(exe),
    )?;
    if cfg!(windows) {
        let app = root().join("apps/desktop");
        let run = |args: &[&str]| -> Result<()> {
            let status = Command::new("cargo")
                .args(args)
                .arg("--locked")
                .arg("--manifest-path")
                .arg(app.join("Cargo.toml"))
                .status()?;
            ensure!(status.success(), "Windows desktop cargo {} failed", args[0]);
            Ok(())
        };
        run(&["fetch"])?;
        let target_dir = build.to_str().context("invalid desktop build path")?;
        run(&[
            "build",
            "--release",
            "--bin",
            "JarvisLine",
            "--target-dir",
            target_dir,
        ])?;
        fs::copy(
            build.join("release/JarvisLine.exe"),
            stage.join("JarvisLine.exe"),
        )?;
        write_json(
            &stage.join("desktop.json"),
            &serde_json::json!({
                "ui_language": "en", "first_run_piper": true
            }),
        )?;
        let notices = Command::new("pwsh")
            .current_dir(root())
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-File",
                "scripts/desktop-preview-notices.ps1",
                "-Target",
                "x86_64-pc-windows-msvc",
                "-Destination",
            ])
            .arg(stage.join("licenses/desktop"))
            .status()?;
        ensure!(
            notices.success(),
            "Collecting desktop dependency notices failed"
        );
        marketplace(&stage.join("codex-plugin"))?;
    }
    voice::bundle(&target, &stage, None)?;
    fs::copy(root().join("LICENSE"), stage.join("LICENSE"))?;
    fs::copy(
        root().join("THIRD_PARTY_NOTICES.md"),
        stage.join("licenses/THIRD_PARTY_NOTICES.md"),
    )?;
    notices::collect(&native.join("Cargo.lock"), &stage.join("licenses/native"))?;
    fs::File::create_new(stage.join(".jarvis-line-native-plugin-hook"))?;
    let deps = if cfg!(windows) {
        ["onnxruntime.dll", "libespeak-ng.dll"]
    } else {
        ["libonnxruntime.so", "libespeak-ng.so"]
    };
    for path in deps
        .map(|s| stage.join("lib").join(s))
        .into_iter()
        .chain([stage.join("share/espeak-ng-data/phondata")])
    {
        let meta = fs::metadata(&path).with_context(|| path.display().to_string())?;
        ensure!(
            meta.is_file() && meta.len() > 0,
            "missing dependency: {}",
            path.display()
        );
    }
    let mut archive = tempfile::NamedTempFile::new_in(&output)?;
    let ext = if cfg!(windows) {
        let mut zip = ZipWriter::new(archive.as_file_mut());
        zip_tree(&mut zip, &stage, &name)?;
        zip.finish()?;
        "zip"
    } else {
        let mut tar = tar::Builder::new(GzEncoder::new(
            archive.as_file_mut(),
            Compression::default(),
        ));
        tar.append_dir_all(&name, &stage)?;
        tar.into_inner()?.finish()?;
        "tar.gz"
    };
    let path = output.join(format!("{name}.{ext}"));
    archive.persist(&path)?;
    println!("{}", path.display());
    Ok(())
}

fn zip_tree<W: Write + io::Seek>(zip: &mut ZipWriter<W>, path: &Path, prefix: &str) -> Result<()> {
    zip.add_directory(format!("{prefix}/"), SimpleFileOptions::default())?;
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let name = format!(
            "{prefix}/{}",
            entry
                .file_name()
                .into_string()
                .map_err(|_| anyhow::anyhow!("non-UTF8 archive name"))?
        );
        let ty = entry.file_type()?;
        if ty.is_dir() {
            zip_tree(zip, &entry.path(), &name)?;
        } else if ty.is_file() {
            zip.start_file(
                name,
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated),
            )?;
            io::copy(&mut fs::File::open(entry.path())?, zip)?;
        } else {
            bail!("unexpected file type: {name}");
        }
    }
    Ok(())
}
