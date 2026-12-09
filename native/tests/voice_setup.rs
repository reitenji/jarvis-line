#![cfg(target_os = "macos")]

use std::process::Command;

#[test]
fn external_model_checks_refuse_unsafe_paths_before_selection() {
    let fixture = r#"
import json, os, pathlib, shutil, subprocess, sys, tempfile
with tempfile.TemporaryDirectory() as tmp:
    base=pathlib.Path(tmp).resolve()
    home=base/'home'
    runtime=base/'runtime'
    cli=runtime/'bin/jarvis-line'
    cli.parent.mkdir(parents=True)
    shutil.copy2(sys.argv[1], cli)
    for name in ('lib/libonnxruntime.dylib','lib/libespeak-ng.dylib','share/espeak-ng-data/phondata'):
        p=runtime/name
        p.parent.mkdir(parents=True,exist_ok=True)
        p.touch()
    support=home/'Library/Application Support/Jarvis Line'
    support.mkdir(parents=True)
    path=home/'model.onnx'
    bank=home/'voices.bin'
    config=support/'config.json'
    config.write_text(json.dumps(dict(tts='system', model_path=str(path), voices_path=str(bank))))
    original=config.read_bytes()
    bank.write_bytes(b'not a style bank')
    outside=base/'outside'
    outside.write_bytes(b'not an ONNX model')
    def rejects():
        for args in (('kokoro','status'), ('tts','use','kokoro')):
            r=subprocess.run([cli,*args], env={'HOME':str(home),'PATH':''}, cwd=home,
                             capture_output=True,text=True,timeout=10)
            assert r.returncode==1 and 'Missing bundled' not in r.stderr, r
        assert config.read_bytes()==original
    path.symlink_to(outside)
    rejects()
    path.unlink()
    os.link(outside,path)
    rejects()
    path.unlink()
    path.write_bytes(b'model')
    path.chmod(0o666)
    rejects()
    path.chmod(0o600)
    # Safe regular files are not proof that a model can run; incompatible
    # external assets must never be persisted as a successful selection.
    r=subprocess.run([cli,'tts','use','kokoro'],env={'HOME':str(home),'PATH':''},cwd=home,
                     capture_output=True,text=True,timeout=10)
    assert r.returncode==1 and config.read_bytes()==original, r
"#;
    let p = Command::new("python3")
        .args(["-I", "-B", "-c", fixture, env!("CARGO_BIN_EXE_jarvis-line")])
        .output()
        .unwrap();
    assert!(p.status.success(), "{}", String::from_utf8_lossy(&p.stderr));
}

#[test]
fn voice_cli_preserves_unowned_files_and_round_trips_the_gui_inventory() {
    let fixture = r#"
import json, os, pathlib, subprocess, sys, tempfile
with tempfile.TemporaryDirectory() as tmp:
    home = pathlib.Path(tmp)
    def cmd(*args):
        return subprocess.run([sys.argv[1], *args], env={'HOME':tmp, 'PATH':'/usr/bin:/bin'},
                              capture_output=True, text=True, timeout=10)
    def inventory():
        p = cmd('voice','list','--json')
        assert p.returncode == 0, p
        return json.loads(p.stdout)['models']
    assert [m['id'] for m in inventory()] == ['kokoro','piper']
    assert not any(m['installed'] for m in inventory())
    assert cmd('piper','install').returncode == 2
    assert cmd('kokoro','download').returncode == 2
    assert not (home/'Library').exists()
    assert 'supports:' in cmd('tts','capabilities','piper').stdout
    support = home/'Library/Application Support/Jarvis Line'
    piper = support/'Voices/Piper'
    piper.mkdir(parents=True)
    (piper/'personal').write_text('mine')
    assert cmd('voice','uninstall','piper','--yes','--json').returncode != 0
    assert (piper/'personal').read_text() == 'mine'
    kokoro = support/'Voices/Kokoro'
    kokoro.symlink_to(piper, target_is_directory=True)
    assert cmd('kokoro','download','--accept-license','--force').returncode != 0
    assert kokoro.is_symlink() and (piper/'personal').read_text() == 'mine'
    kokoro.unlink()
    def marked(path,label):
        path.mkdir()
        st=path.stat()
        (path/'.jarvis-line-owned').write_text(f'jarvis-line:1:{label}:{st.st_dev}:{st.st_ino}\n')
    marked(kokoro,'Kokoro')
    marked(kokoro/'models','kokoro/models')
    marked(kokoro/'venv','kokoro/venv')
    unknown=kokoro/'venv/personal'
    unknown.write_text('mine')
    result = cmd('voice','uninstall','kokoro','--yes','--json')
    assert result.returncode == 0 and 'preserved' in json.loads(result.stdout)['detail'], result
    assert unknown.read_text() == 'mine' and not (kokoro/'models').exists()
    assert (piper/'personal').read_text() == 'mine'
"#;
    let result = Command::new("python3")
        .args(["-I", "-B", "-c", fixture, env!("CARGO_BIN_EXE_jarvis-line")])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}

#[test]
fn signed_app_uninstall_preserves_unowned_models_settings_and_neighbors() {
    let fixture = r#"
import json, os, pathlib, plistlib, shutil, subprocess, sys, tempfile
with tempfile.TemporaryDirectory() as tmp:
    base=pathlib.Path(tmp).resolve()
    home=base/'home'
    contents=base/'Fixture.app/Contents'
    runtime=contents/'Resources/runtime'
    cli=runtime/'bin/jarvis-line'
    cli.parent.mkdir(parents=True)
    shutil.copy2(sys.argv[1],cli)
    (runtime/'.jarvis-line-bundled').touch()
    mac=contents/'MacOS'
    mac.mkdir()
    shutil.copy('/usr/bin/true',mac/'Fixture')
    (contents/'Info.plist').write_bytes(plistlib.dumps(dict(CFBundleIdentifier='dev.jarvisline.manager',
        CFBundleExecutable='Fixture',CFBundleVersion='1',CFBundlePackageType='APPL')))
    subprocess.run(['/usr/bin/codesign','--force','--sign','-',contents.parent],capture_output=True,check=True)
    support=home/'Library/Application Support/Jarvis Line'
    voices=support/'Voices'
    piper=voices/'Piper'
    piper.mkdir(parents=True)
    mine=piper/'personal'
    mine.write_text('not an owned voice')
    kok=voices/'Kokoro'
    for d,label in ((kok,'Kokoro'),(kok/'models','kokoro/models')):
        d.mkdir()
        st=d.stat()
        (d/'.jarvis-line-owned').write_text(f'jarvis-line:1:{label}:{st.st_dev}:{st.st_ino}\n')
    config=support/'config.json'
    config.write_text(json.dumps(dict(tts='system',preserve='user config')))
    original=config.read_bytes()
    neighbor=support/'user-file'
    neighbor.write_text('keep')
    def uninstall(*flags):
        p=subprocess.run([cli,'voice','uninstall-app','--yes','--json',*flags],
                         env={'HOME':str(home),'PATH':'/usr/bin:/bin'},capture_output=True,text=True,timeout=15)
        assert p.returncode==0 and json.loads(p.stdout)['ok'],p
    uninstall('--keep-voices')
    assert kok.exists()
    uninstall()
    assert not kok.exists() and mine.read_text()=='not an owned voice'
    assert config.read_bytes()==original and neighbor.read_text()=='keep'
"#;
    let p = Command::new("python3")
        .args(["-I", "-B", "-c", fixture, env!("CARGO_BIN_EXE_jarvis-line")])
        .output()
        .unwrap();
    assert!(p.status.success(), "{}", String::from_utf8_lossy(&p.stderr));
}
