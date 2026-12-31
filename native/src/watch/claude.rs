//! Unix stdin hook entry point. Hook errors must never alter provider decisions.
use super::{claude_events, events, launch_for, Store};
use jarvis_line_native::integrations::{self, rules};
use serde_json::Value;
use std::{
    io::{self, Read},
    path::Path,
};

const LIMIT: u64 = 1024 * 1024;

/// A disabled hook can exit before Claude finishes writing its event. Drain
/// the same bounded input without parsing or saving any of the payload.
pub(super) fn discard_input() {
    use io::IsTerminal;
    let input = io::stdin();
    if !input.is_terminal() {
        let _ = io::copy(&mut input.lock().take(LIMIT + 1), &mut io::sink());
    }
}

pub(super) fn hook(store: &Store, bin: &Path, event: &str) -> io::Result<()> {
    let mut bytes = Vec::new();
    io::stdin().lock().take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Ok(());
    }
    let Ok(p) = serde_json::from_slice::<Value>(&bytes) else {
        return Ok(());
    };
    let Some(key) = integrations::claude_hook_key(&p) else {
        return Ok(());
    };
    if p["hook_event_name"] != event {
        return Ok(());
    }
    let cfg = super::update::listening_config(store, rules::runtime_cutoff(&store.state()?))?;
    if !integrations::enabled(&cfg, "claude")
        || (claude_events::hook_child(&p) && !integrations::subagents(&cfg, "claude"))
    {
        return Ok(());
    }
    if let Some(a) = claude_events::hook_action(&p, event, &cfg) {
        let _lock = store.lock()?;
        let mut s = store.state()?;
        events::finish(
            store,
            bin,
            &mut s,
            &key,
            a,
            &cfg,
            events::Origin::claude_hook(store, &key, &cfg, &p),
        )?;
    }
    if matches!(event, "SessionStart" | "Stop") {
        launch_for(store, bin, false, p["session_id"].as_str())?;
    }
    if event == "SessionStart" {
        super::session::send(store, &cfg, "claude", &p)?;
    }
    Ok(())
}
