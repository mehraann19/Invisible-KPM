# Invisible-KPM

Standalone pure-Rust KernelPatch Module (`INVISIBLEX`), game memory patcher (`invisiblex`), and offline `.sh` runner by `sheikhmehraann`.

## Structure

- `kpm/`: `#[no_std]` `aarch64-unknown-none` ELF64 `ET_REL` KernelPatch Module.
  - `invisiblex_013.kpm` (`--features kp013`) for KernelPatch `0.13.x`.
  - `invisiblex_014.kpm` (`--features kp014`) for KernelPatch `0.14.0+`.
  - Intercepts `__NR_getresuid` (`148`) for root-only (`uid == 0`) process memory R/W (`access_process_vm`, `vmalloc` / `vmalloc_noprof`) and `fsnotify` for `/proc` (`0x9fa0`) filtering.
- `client/`: Static `aarch64-unknown-linux-musl` Rust CLI (`invisiblex`) with `probe`, `status`, `pid`, `base`, `read`, `write`, and `apply`.
- `scripts/invisiblex.sh`: Standalone offline launcher (auto-selects `013` or `014` KPM via `kpatch kpver`, loads with `on`, and applies `scripts/patches.conf` when the target game is running).
- `scripts/patches.conf`: Offset-patch table (`<lib>:<hex_offset>:<hex_bytes>`).

## Usage

```sh
su -c "sh /data/local/tmp/invisiblex/invisiblex.sh com.garena.game.ffi"
```

## Credits

- `bmax121` — [KernelPatch](https://github.com/bmax121/KernelPatch)
- `rifsxd` — [KPatch-Next](https://github.com/KernelSU-Next/KPatch-Next)
- `riboff01` — `FORGEX-KPM` architecture reference
