use super::*;
use flate2::read::GzDecoder;
use std::{io, path::Component};

fn relative(path: &Path) -> Result<()> {
    ensure!(
        path.components()
            .all(|p| matches!(p, Component::Normal(_) | Component::CurDir))
            && !path.as_os_str().is_empty(),
        "unsafe archive member: {path:?}"
    );
    Ok(())
}

fn unpack(archive: &Path, dest: &Path) -> Result<()> {
    let file = fs::File::open(archive)?;
    if archive.extension().is_some_and(|s| s == "zip") {
        let mut zip = zip::ZipArchive::new(file)?;
        for i in 0..zip.len() {
            let mut member = zip.by_index(i)?;
            let path = member.enclosed_name().context("unsafe zip member")?;
            relative(&path)?;
            ensure!(!member.is_symlink(), "archive contains symlink");
            let path = dest.join(path);
            if member.is_dir() {
                fs::create_dir_all(path)?;
            } else {
                fs::create_dir_all(path.parent().context("missing parent")?)?;
                io::copy(&mut member, &mut fs::File::create_new(path)?)?;
            }
        }
    } else {
        for member in tar::Archive::new(GzDecoder::new(file)).entries()? {
            let mut member = member?;
            relative(&member.path()?)?;
            let kind = member.header().entry_type();
            ensure!(
                kind.is_file() || kind.is_dir(),
                "archive contains link or special file"
            );
            ensure!(
                member.unpack_in(dest)?,
                "archive member escaped destination"
            );
        }
    }
    Ok(())
}

pub fn interpreter(name: &str) -> bool {
    name.starts_with("python")
        || name.starts_with("libpython")
        || name == "site-packages"
        || [".py", ".pyc", ".whl"].iter().any(|s| name.ends_with(s))
}

pub fn verify(archive: &Path, verify_models: bool) -> Result<()> {
    let extract = tempfile::tempdir()?;
    unpack(archive, extract.path())?;
    let mut clis = Vec::new();
    let exe = format!("jarvis-line{}", env::consts::EXE_SUFFIX);
    for entry in WalkDir::new(extract.path()) {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_lowercase();
        ensure!(
            !interpreter(&name),
            "interpreter content: {}",
            entry.path().display()
        );
        if entry.depth() == 3
            && entry.file_type().is_file()
            && name == exe
            && entry.path().parent().and_then(Path::file_name) == Some("bin".as_ref())
        {
            clis.push(entry.into_path());
        }
    }
    ensure!(
        clis.len() == 1,
        "expected one packaged CLI, found {}",
        clis.len()
    );
    if cfg!(windows) {
        let root = clis[0]
            .parent()
            .and_then(Path::parent)
            .context("missing desktop root")?;
        artifact::marketplace(&root.join("codex-plugin"))?;
    }
    let home = Home::new(&clis[0])?;
    let instructions = home.account.join(".codex/AGENTS.md");
    let original = optional(&instructions)?;
    ensure!(
        home.run(&["--version"], None)?.starts_with("jarvis-line "),
        "invalid version"
    );
    ensure!(
        home.run(&["instructions", "print", "--language", "English"], None)?
            .contains("English"),
        "missing instructions"
    );
    if verify_models {
        for (engine, action) in [("piper", "install"), ("kokoro", "download")] {
            home.run(&[engine, action, "--accept-license"], None)?;
            home.run(&[engine, "verify"], None)?;
            home.run(&["tts", "use", engine], None)?;
            home.config(json!({"fallback_tts":null}))?;
            ensure!(
                home.json(&["config", "get", "tts"], None)? == engine,
                "unexpected backend"
            );
            models::render(&home, engine, engine)?;
            println!("{engine}_native_render_ok");
        }
    }
    let fixture = home.path().join(format!("sink{}", env::consts::EXE_SUFFIX));
    ensure!(
        Command::new("rustc")
            .arg(Path::new(ROOT).join("scripts/test-fixtures/voice-sink.rs"))
            .arg("-o")
            .arg(&fixture)
            .status()?
            .success(),
        "compile silent sink"
    );
    let sink = home.path().join("spoken.txt");
    home.config(json!({"tts":"command","command":[fixture,sink,"{text}"],"fallback_tts":null,"final_chime_enabled":false,"speak_mode":"commentary_and_final","warm_tts":false,"message_template":"{line}","speech_enabled":true}))?;
    ensure!(
        home.json(&["config", "get", "tts"], None)? == "command",
        "command sink not selected"
    );
    home.running(||{
        for (n,phase) in [(1,"commentary"),(2,"final_answer")]{
            home.run(&["emit","--stdin"],Some(json!({"version":1,"source":"smoke","phase":phase,"session_id":format!("session-{n}"),"line":format!("Message {n}.")})))?;
        }
        deliveries(&sink,["Message 1.","Message 2."])
    })?;
    ensure!(optional(&instructions)? == original, "AGENTS.md changed");
    println!("native_archive_two_session_delivery_ok");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unpacks_deflated_portable_zip() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let archive = tmp.path().join("portable.zip");
        let mut writer = zip::ZipWriter::new(fs::File::create_new(&archive)?);
        writer.start_file(
            "JarvisLine/bin/fixture",
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated),
        )?;
        writer.write_all(b"packaged contents")?;
        writer.finish()?;
        let dest = tmp.path().join("extracted");
        unpack(&archive, &dest)?;
        ensure!(fs::read(dest.join("JarvisLine/bin/fixture"))? == b"packaged contents");
        Ok(())
    }
    #[test]
    fn rejects_escape() {
        assert!(relative(Path::new("../outside")).is_err());
        assert!(relative(Path::new("/absolute")).is_err());
    }
}
