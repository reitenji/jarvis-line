# OpenAI TTS Recipe

Supply a trusted executable that accepts text, calls the speech API, and writes
audio to the requested file. No OpenAI wrapper is bundled. For example, if
your executable is named `my-openai-tts` and accepts these arguments:

```bash
jarvis-line tts use command \
  --mode file \
  --command 'my-openai-tts --text {text} --output {output}' \
  --player 'ffplay -nodisp -autoexit -loglevel quiet {output}'
```

Both the wrapper and player must be available to the runtime. The wrapper
sends spoken text to OpenAI.

Recommended environment:

```bash
export OPENAI_API_KEY=...
```

Keep API keys in environment variables. Do not put secrets directly in Jarvis Line config.
