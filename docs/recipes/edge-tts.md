# Edge TTS Recipe

This optional example requires the external `edge-tts` executable and an
audio player on the runtime's PATH. Neither is installed by Jarvis Line.
Edge TTS sends spoken text to its provider.

Use Turkish voice in play mode by wrapping Edge TTS in a small script, or use file mode:

```bash
jarvis-line tts use command \
  --mode file \
  --command 'edge-tts --voice tr-TR-AhmetNeural --text {text} --write-media {output}' \
  --player 'ffplay -nodisp -autoexit -loglevel quiet {output}'
```

On macOS you can use:

```bash
jarvis-line tts use command \
  --mode file \
  --command 'edge-tts --voice tr-TR-AhmetNeural --text {text} --write-media {output}' \
  --player 'afplay {output}'
```
