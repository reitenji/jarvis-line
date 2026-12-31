use jarvis_line_native::paths::Layout;
use std::path::Path;

// Mirror the child CLI's env_clear without inheriting the test runner's XDG directories.
pub fn layout(home: &Path) -> Layout {
    #[cfg(target_os = "linux")]
    {
        let state = home.join(".local/state/jarvis-line");
        Layout {
            config: home.join(".config/jarvis-line"),
            data: home.join(".local/share/jarvis-line"),
            runtime: state.join("Runtime"),
            logs: state.join("Logs"),
            cache: home.join(".cache/jarvis-line"),
        }
    }
    #[cfg(not(target_os = "linux"))]
    Layout::for_home(home)
}
