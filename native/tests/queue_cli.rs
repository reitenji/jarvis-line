#![cfg(unix)]

use std::{env, path::Path, process::Command};

// Exercise both implementations on one real queue; the staged native binary
// has no sibling interpreter, so successful calls cannot be Python fallbacks.
fn fixture(check: &str) {
    let setup = r#"
import contextlib, io, json, os, shutil, stat, subprocess, sys, tempfile, time
from pathlib import Path
tmp = tempfile.TemporaryDirectory()
home = Path(tmp.name)
os.environ.update(HOME=str(home), CODEX_HOME=str(home / 'decoy'))
sys.path.insert(0, sys.argv[1])
from jarvis_line import cli, audio_worker
bin = Path(shutil.copy2(sys.argv[2], home / 'jarvis-line'))
queue, lock = cli.QUEUE_PATH, cli.RUNTIME_LOCK_PATH
def run(*args):
    return subprocess.run([bin, 'queue', *args], capture_output=True, text=True, timeout=4)
def output(command, stdout, stderr='', rc=0):
    assert (command.returncode, command.stdout, command.stderr) == (rc, stdout, stderr), command
"#;
    let src = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("src");
    let out = Command::new("python3")
        .args(["-I", "-B", "-c"])
        .arg(format!("{setup}\n{check}"))
        .arg(src)
        .arg(env!("CARGO_BIN_EXE_jarvis-line"))
        .env_clear()
        .env("PATH", env::var_os("PATH").unwrap_or_default())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn status_matches_python_and_never_creates_state() {
    fixture(
        r#"
empty = 'Jarvis Line queue\njobs: 0\n'
output(run('status'), empty)
assert not (home / '.codex').exists()
jobs = [{'phase': 'final', 'message_id': 'id 1', 'jarvis_line': 'ü🌅' * 41},
        {'jarvis_line': None}, {'phase': 'attention', 'message_id': 42, 'jarvis_line': False}]
cli.save_json(queue, {'jobs': jobs})
before = queue.read_bytes()
with contextlib.redirect_stdout(io.StringIO()) as expected:
    cli.queue_status(None)
output(run('status'), expected.getvalue())
assert queue.read_bytes() == before and not lock.exists()
queue.write_bytes(b'{bad')
output(run('status'), empty)
assert not Path(os.environ['CODEX_HOME']).exists()
"#,
    );
}

#[test]
fn clear_shares_pythons_nonblocking_lock_and_atomically_replaces_the_queue() {
    fixture(
        r#"
os.umask(0)
output(run('clear'), 'Cleared Jarvis Line queue.\n')
assert stat.S_IMODE(lock.stat().st_mode) == 0o600
cli.save_json(queue, {'jobs': [{'phase': 'final'}], 'obsolete_key': True})
lock_inode = lock.stat().st_ino
with queue.open('rb') as old:
    original = old.read()
    with audio_worker.try_file_lock(lock) as acquired:
        assert acquired
        output(run('clear'), '', 'The runtime queue is busy; try again.\n', 1)
        output(run('status'), 'Jarvis Line queue\njobs: 1\n- final None \n')
        assert queue.read_bytes() == original
    start = time.time_ns() // 10**6
    output(run('clear'), 'Cleared Jarvis Line queue.\n')
    cleared = cli.load_json(queue, None)
    ts = cleared['updated_ts_ms']
    assert start <= ts <= time.time_ns() // 10**6
    assert queue.read_bytes() == (json.dumps({'jobs': [], 'updated_ts_ms': ts}, indent=2) + '\n').encode()
    old.seek(0)
    assert old.read() == original and os.fstat(old.fileno()).st_ino != queue.stat().st_ino
assert stat.S_IMODE(queue.stat().st_mode) == 0o600
assert lock.stat().st_ino == lock_inode
assert set(queue.parent.iterdir()) == {lock, queue}
audio_worker.update_json(queue, {}, lambda data: data['jobs'].append({'phase': 'again'}), lock)
output(run('status'), 'Jarvis Line queue\njobs: 1\n- again None \n')
"#,
    );
}

#[test]
fn refuses_redirected_queue_lock_and_directories() {
    fixture(
        r#"
queue.parent.mkdir(parents=True)
target = home / 'outside'
target.write_text('{"jobs":[{"jarvis_line":"not for display"}]}')
original = target.read_bytes()
for path in (queue, lock):
    path.symlink_to(target)
    assert run('clear').returncode == 1 and path.is_symlink()
    assert 'not for display' not in run('status').stdout
    assert target.read_bytes() == original
    path.unlink()
    lock.unlink(missing_ok=True)
os.link(target, queue)
assert run('clear').returncode == 1 and queue.samefile(target)
assert 'not for display' not in run('status').stdout
queue.unlink()
lock.unlink(missing_ok=True)
os.mkfifo(queue)
assert run('clear').returncode == 1 and run('status').returncode == 1
queue.unlink()
lock.unlink(missing_ok=True)
queue.parent.rmdir()
outside = home / 'outside-dir'
outside.mkdir()
for path in (queue.parent, home / '.codex'):
    if path.exists(): path.rmdir()
    path.symlink_to(outside, target_is_directory=True)
    assert run('clear').returncode == 1 and not list(outside.iterdir())
    path.unlink()
"#,
    );
}

#[test]
fn failed_write_keeps_original_and_releases_lock() {
    fixture(
        r#"
import resource, signal
cli.save_json(queue, {'jobs': [{'phase': 'keep'}]})
original = queue.read_bytes()
def limit_child():
    resource.setrlimit(resource.RLIMIT_FSIZE, (1, 1))
    signal.signal(signal.SIGXFSZ, signal.SIG_IGN)
p = subprocess.run([bin, 'queue', 'clear'], preexec_fn=limit_child,
                   capture_output=True, text=True, timeout=4)
assert p.returncode == 1 and not p.stdout and 'busy' not in p.stderr
assert queue.read_bytes() == original and set(queue.parent.iterdir()) == {queue, lock}
with audio_worker.try_file_lock(lock) as acquired: assert acquired
"#,
    );
}
