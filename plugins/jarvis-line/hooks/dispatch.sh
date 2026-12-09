#!/bin/sh
exec >/dev/null 2>&1
cli=${JARVIS_LINE_PLUGIN_CLI-'/Applications/Jarvis Line.app/Contents/Resources/runtime/bin/jarvis-line'}
case "$cli" in
    /*/bin/jarvis-line) ;;
    *) exit 0 ;;
esac
[ -f "$cli" ] && [ -x "$cli" ] || exit 0
case "$1" in
    SessionStart) exec </dev/null ;;
    PermissionRequest) ;;
    *) exit 0 ;;
esac
bin=${cli%/*}
# Old and unmarked installations keep their own hooks.
[ -f "${bin%/*}/.jarvis-line-native-plugin-hook" ] || exit 0
"$cli" plugin-hook "$1"
exit 0
