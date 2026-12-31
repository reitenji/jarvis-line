#!/bin/sh
exec 2>/dev/null
cli=${JARVIS_LINE_PLUGIN_CLI-'/Applications/Jarvis Line.app/Contents/Resources/runtime/bin/jarvis-line'}
case "$cli" in
    /*/bin/jarvis-line) ;;
    *) exit 0 ;;
esac
[ -f "$cli" ] && [ -x "$cli" ] || exit 0
case "$1" in
    SessionStart) ;;
    PermissionRequest) exec >/dev/null ;;
    *) exit 0 ;;
esac
bin=${cli%/*}
# Old and unmarked installations keep their own hooks.
[ -f "${bin%/*}/.jarvis-line-native-plugin-hook" ] || exit 0
if [ "$1" = SessionStart ]; then
    response=$("$cli" plugin-hook "$1") || exit 0
    case "$response" in
        '{"hookSpecificOutput":{'*) printf '%s\n' "$response" ;;
    esac
else
    "$cli" plugin-hook "$1"
fi
exit 0
