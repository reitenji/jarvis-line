# Codex instructions

Jarvis Line uses Codex's `AGENTS.md` to ask for one short spoken update. Choose where Codex should read the block, then print it and paste it into that file.

On Windows or Mac, choose **Integrations → Codex → Copy instructions**. For [Claude Code](CLAUDE-CODE.md), choose the matching section and paste its block into `CLAUDE.md`. Each assistant has its own speech mode and **Include subagents** preference.

## Choose Scope

| Scope | Use When | Example Location |
|---|---|---|
| Project | You want Jarvis Line for one repository or workspace | `./AGENTS.md` |
| Global/user | You want the same instruction across projects | `AGENTS.md` in your Codex home, usually `~/.codex/AGENTS.md` |

Print the instruction and review the text before pasting it.

```bash
jarvis-line instructions print codex --language "English"
```

Install the Codex hooks with `jarvis-line install codex` or **Integrations → Codex → Connect** in the desktop app. Review the hooks in Codex, then start a new session to load the instructions.

For a shorter instruction block, request the minimal style.

```bash
jarvis-line instructions print codex --language "English" --style minimal
```

## Default Instruction

The installed instruction tells the agent to include exactly one line like:

```text
Jarvis line: The requested change is implemented and verified.
```

The default instruction is strict on purpose:

- every final response must include exactly one `Jarvis line: ...`
- meaningful progress/commentary messages should include one
- normal user-facing text stays in the user's language
- the spoken Jarvis line follows the selected instruction language
- secrets, raw logs, code, and long file contents are forbidden in spoken lines

The same instruction template can be generated for any spoken language by changing `--language`.

```bash
jarvis-line instructions print codex --language "German"
jarvis-line instructions print codex --language "Japanese"
jarvis-line instructions print codex --language "Brazilian Portuguese"
```

Default English instruction:

```markdown
## Jarvis Line

Jarvis Line is enabled for this agent.

Every final assistant response must include exactly one spoken status line using this format:

`Jarvis line: <one short spoken summary>`

Rules:
- Any `Jarvis line` must be written in English.
- Include exactly one `Jarvis line: ...` line in every final response.
- Include one `Jarvis line: ...` line in meaningful commentary/progress updates, such as starting work, changing approach, hitting a blocker, or verifying results.
- Do not include more than one `Jarvis line: ...` line in a single commentary/progress message.
- Keep each Jarvis line to one short natural sentence.
- Use Jarvis lines only for status, completion, or the next action.
- Do not include secrets, private data, raw logs, code, or long file contents in the Jarvis line.
- Do not start normal messages with phrases like "Jarvis here" or similar persona announcements.
- Keep normal user-facing text in the user's language unless there is a separate reason to switch.
- If the response language differs from the Jarvis line language rule, only the Jarvis line is governed by this section.
- Before sending any final response, verify that it includes exactly one `Jarvis line: ...` line.
```

## Language Choice

The instruction language and TTS language must match.

Recommended default:

```bash
jarvis-line instructions print codex --language "English"
```

Turkish instructions:

```bash
jarvis-line instructions print codex --language "Turkish"
```

Then manually paste the printed `## Jarvis Line` section into the correct instruction file.

After editing the file, check the result:

```bash
jarvis-line instructions doctor codex
```

`instructions install` still exists for disposable files or advanced users who explicitly want Jarvis Line to edit an instruction file:

```bash
jarvis-line instructions install codex --language "English" --replace
```

Replacement is limited to the section marked by a previous install. For a
manually pasted or older unmarked section, use `instructions print` and edit
the section yourself; the installer will not guess its boundaries.

On macOS and Linux, replacement also requires the file's owner, group, and
permissions to be preserved. If an extended access control list (ACL) is
present or permissions cannot be verified, the installer leaves the original
untouched. Use `instructions print` and edit the file yourself; there is no
need to weaken its permissions.

Notes:

- `--language "English"` keeps the spoken line English and works well with Kokoro English voices.
- `--language "Turkish"` makes the agent write Turkish Jarvis lines; your selected TTS voice must also be Turkish.
- There is no automatic language matching mode. Pick the exact spoken language you want Jarvis Line to use.
