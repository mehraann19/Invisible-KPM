#!/system/bin/sh
set -eu

DIR="$(cd "$(dirname "$0")" && pwd)"
CLI="$DIR/invisiblex"
CONF="${3:-$DIR/patches.conf}"
PKG="${1:-com.garena.game.ffi}"
KPM_KEY="${2:-}"

if [ ! -x "$CLI" ]; then
    chmod +x "$CLI"
fi

if ! "$CLI" probe >/dev/null 2>&1; then
    if [ -n "$KPM_KEY" ] && command -v kpatch >/dev/null 2>&1; then
        KPVER="$(kpatch "$KPM_KEY" kpver 2>/dev/null || echo 0)"
        case "$KPVER" in
            *0.14*|*0e0*) KPM="$DIR/invisiblex_014.kpm" ;;
            *) KPM="$DIR/invisiblex_013.kpm" ;;
        esac
        kpatch "$KPM_KEY" kpm load "$KPM" "on"
    fi
fi

"$CLI" probe
"$CLI" status
"$CLI" hwbp-caps

PID=""
for _ in $(seq 1 30); do
    PID="$("$CLI" pid "$PKG" 2>/dev/null || true)"
    [ -n "$PID" ] && break
    sleep 1
done

if [ -z "$PID" ]; then
    echo "error: $PKG not running" >&2
    exit 1
fi

echo "target pid=$PID ($PKG)"
if [ -f "$DIR/overlay.dex" ] && [ -x /system/bin/app_process64 ]; then
    pkill -f "invisiblex menu" >/dev/null 2>&1 || true
    nohup "$CLI" menu "$PKG" "$CONF" >"$DIR/menu.log" 2>&1 &
    sleep 1
    cat "$DIR/menu.log"
    echo "Volume Up: open/close InvisibleX overlay menu"
else
    "$CLI" hwbp-apply "$PID" "$CONF"
fi
