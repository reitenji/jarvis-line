# Codex instructions

In the development build, choose **Assistants → Codex → View instructions**. The first setup proposes **Automatic**. Existing installations without a selected mode use **Manual**. To skip editing `AGENTS.md`, select **Automatic**, review the text, choose **Apply all**. The next eligible SessionStart can send the updated rules. Enable and trust the direct SessionStart hook or the updated Codex plugin. The hook passes the selected language, style and directions as session context. [Instruction modes and privacy](../apps/desktop/README.md#instruction-mode)

In **Manual**, choose **Copy instructions** and paste the block into the file for your preferred scope. [Claude Code](CLAUDE-CODE.md) has its own setting. Existing file rules still apply in all modes.

For speech, the assistant writes a visible one-sentence summary alongside the answer. It should describe what changed, a result, a blocker or the next step. The app skips replies without the marked line, even if an older setup allowed unmarked text. Permission and input alerts work independently.

Choose **Assistants → Codex → Details → Check approval** to review registration and approval separately. A resumed chat can retain earlier instructions. The hook skips a matching profile on resume and sends new rules after a change. Keep using a chat that already produces the marked summary. If old language or style rules persist after a change, try a new chat.

## Moving from Manual to Automatic

1. Check that SessionStart is trusted. Choose **Start listening** if you previously stopped the listener.
2. Select **Automatic** and choose **Apply all**. At the next session start, look for **instructions sent** under **Assistants → Codex → Details**.
3. Back up the instruction file. Remove only the old spoken-line rules, including any fixed language, format and style requirements. Keep unrelated instructions such as an assistant name, coding conventions and commit rules. Review project files as well.
4. Check the next marked reply for the selected language and style. To return to **Manual**, select it, apply the change and restore the speech block.

**Stop listening** suppresses playback and new automatic instructions until you choose **Start listening**. It leaves hook approval and instruction files intact. Instructions already in a chat can still produce visible summaries. Starting again skips replies from the stopped interval.

## Choose Scope

| Scope | Use When | Example Location |
|---|---|---|
| Project | You want Jarvis Line for one repository or workspace | `./AGENTS.md` |
| Global/user | You want the same instruction across projects | `AGENTS.md` in your Codex home, usually `~/.codex/AGENTS.md` |

Print the instruction and review the text before pasting it.

```bash
jarvis-line instructions print codex --language "English"
```

Install the Codex hooks with `jarvis-line install codex` or **Assistants → Codex → Connect** in the desktop app. Review the hooks in Codex, then start a new session to load the instructions.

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
<!-- jarvis-line:begin -->
## Jarvis Line

Add a spoken status line using this format:

`Jarvis line: <one short spoken summary>`

Rules:
- Any `Jarvis line` must be written in English.
- Include exactly one `Jarvis line: ...` line in every final response.
- Include one `Jarvis line: ...` line in meaningful commentary/progress updates, such as starting work, changing approach, hitting a blocker, or verifying results.
- Do not include more than one `Jarvis line: ...` line in a single commentary/progress message.
- Write one short, visible sentence summarizing the actual result, progress, blocker or next action. Avoid generic notices or copying the first sentence.
- Place the spoken line on its own, outside code blocks and HTML comments.
- Keep spoken content free of secrets, private data, raw logs, code, and long file contents.
- Do not start normal messages with phrases like "Jarvis here" or similar persona announcements.
- Keep ordinary text in the user's language; the language rule above applies only to the spoken line.
- Before sending any final response, verify that it includes exactly one `Jarvis line: ...` line.
<!-- jarvis-line:end -->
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
