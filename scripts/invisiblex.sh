#!/system/bin/sh
DIR="$(cd "$(dirname "$0")" && pwd)"
PATH="$DIR:/data/adb/modules/KPatch-Next/bin:/data/adb/ksu/bin:/data/adb/ap/bin:$PATH"

if [ "$(id -u)" -ne 0 ]; then
    echo "[-] Run as root"
    exit 1
fi

command -v kpatch >/dev/null 2>&1 || { echo "[-] kpatch not found"; exit 1; }
command -v "$DIR/invisiblex" >/dev/null 2>&1 || { echo "[-] invisiblex binary not found in $DIR"; exit 1; }

KPVER=$(kpatch kpver 2>/dev/null)
case "$KPVER" in
    0xe*|0x10*) KPM="$DIR/invisiblex_014.kpm" ;;
    *) KPM="$DIR/invisiblex_013.kpm" ;;
esac

[ -f "$KPM" ] || { echo "[-] KPM not found: $KPM"; exit 1; }

kpatch kpm unload INVISIBLEX >/dev/null 2>&1
kpatch kpm load "$KPM" on || { echo "[-] Failed to load $KPM"; exit 1; }

"$DIR/invisiblex" probe || exit 1
"$DIR/invisiblex" status

PKG="${1:-com.garena.game.ffi}"
CONF="${2:-$DIR/patches.conf}"

if [ -f "$CONF" ]; then
    PID=$("$DIR/invisiblex" pid "$PKG" 2>/dev/null)
    if [ -n "$PID" ]; then
        "$DIR/invisiblex" apply "$PID" "$CONF"
    else
        echo "[*] $PKG not running; KPM ready for manual invisiblex commands"
    fi
fi
