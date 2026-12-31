# Custom TTS Command Recipes

Jarvis Line can call any TTS command that accepts text.

## Play Mode

The command plays audio itself.

```bash
jarvis-line tts use command --command 'my-tts --text {text_json}'
```

Use a fixed executable for both the command and the optional player. Placeholders
belong in arguments, not in the program name. Pass text directly to your wrapper;
do not interpret it as shell source.

Supported argument placeholders:

- `{text}`: raw text
- `{text_json}`: JSON-escaped text
- `{output}`: output file path for file mode

## File Mode

The command writes audio to `{output}`, then Jarvis Line runs a player. On macOS and Linux file mode requires a nonempty `--player` command. If an older setup lacks a player, configure one before retrying. Use play mode if the command plays audio itself.

```bash
jarvis-line tts use command \
  --mode file \
  --command 'my-tts --text {text_json} --output {output}' \
  --player 'ffplay -nodisp -autoexit -loglevel quiet {output}'
```

## Advanced Backend Settings

For custom command backends, advanced users may store backend-specific values:

```bash
jarvis-line config set custom_voice_id abc123
jarvis-line config set backend_region eu
```
