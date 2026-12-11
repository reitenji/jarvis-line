//! Unix stdin hook entry point. Hook errors must never alter provider decisions.
use super::{claude_events, events::admit, launch_for, Store};
use serde_json::Value;
use std::{
    io::{self, Read},
    path::Path,
};

pub(super) fn hook(store: &Store, bin: &Path, event: &str) -> io::Result<()> {
    const LIMIT: u64 = 1024 * 1024;
    let mut bytes = Vec::new();
    io::stdin().lock().take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Ok(());
    }
    let Ok(p) = serde_json::from_slice::<Value>(&bytes) else {
        return Ok(());
    };
    let Some(key) = jarvis_line_native::integrations::claude_hook_key(&p) else {
        return Ok(());
    };
    if p["hook_event_name"] != event {
        return Ok(());
    }
    let cfg = store.config()?;
    if !jarvis_line_native::integrations::enabled(&cfg, "claude")
        || (!p["agent_id"].is_null()
            && !jarvis_line_native::integrations::subagents(&cfg, "claude"))
    {
        return Ok(());
    }
    if let Some(a) = claude_events::hook_action(&p, event, &cfg) {
        let _lock = store.lock()?;
        let mut s = store.state()?;
        admit(store, bin, &mut s, &key, a, &cfg)?;
    }
    if matches!(event, "SessionStart" | "Stop") {
        launch_for(store, bin, false, p["session_id"].as_str())?;
    }
    Ok(())
}
