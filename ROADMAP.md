# Jarvis Line roadmap

## Planned for the shared macOS and Windows release

### Choose whether Codex subagents speak

In completions-only mode, a delegated agent can finish while the main Codex conversation is still working. Add a **Speak subagent updates** switch in **Settings → Speech** on both desktops. It will default to off for new and existing installations.

| Setting | What you will hear |
| --- | --- |
| Off | Updates from the Codex conversations you start. Delegated agents finish silently. |
| On | Updates from those conversations and their delegated agents. Completions-only mode still speaks only final responses. |

The main conversation can announce its own result in either mode. When an agent inherits conversation history, Jarvis should speak each eligible new update once and skip copied messages. User-facing permission and input alerts will continue to follow the separate attention setting.

**Release criterion.** Verify both switch positions on macOS and Windows with a parent conversation and a delegated agent. Repeat after restarting Jarvis to confirm the preference persists and earlier completions are not replayed. Ship both desktop versions together after these checks pass.
