use std::env;
use std::fs;
use std::os::unix::fs::FileExt;
use std::process;

mod engine;

const NR_GETRESUID: libc::c_long = 148;
const IVX_MAGIC: u64 = 0x49565850;
const CMD_PROBE: u64 = 0;
const CMD_READ_MEM: u64 = 1;
const CMD_WRITE_MEM: u64 = 2;
const CMD_STATUS: u64 = 3;
pub(crate) const CMD_HWBP_CAPS: u64 = 4;
pub(crate) const CMD_HWBP_ADD: u64 = 5;
pub(crate) const CMD_HWBP_CLEAR: u64 = 6;
const CMD_HWBP_STAT: u64 = 7;

#[repr(C)]
struct MemRequest {
    pid: i32,
    flags: u32,
    addr: u64,
    buf: u64,
    len: u64,
}

#[repr(C)]
pub(crate) struct HwbpRequest {
    pub(crate) tid: i32,
    pub(crate) mode: u32,
    pub(crate) addr: u64,
    pub(crate) val_bits: u64,
}

pub(crate) fn kpm_call(cmd: u64, arg: u64) -> i64 {
    unsafe { libc::syscall(NR_GETRESUID, IVX_MAGIC, cmd, arg) as i64 }
}

pub(crate) fn probe() -> Result<u64, String> {
    let ver = kpm_call(CMD_PROBE, 0);
    if ver <= 0 {
        let err = std::io::Error::last_os_error();
        return Err(format!("INVISIBLEX KPM not active (rc={}, err={})", ver, err));
    }
    Ok(ver as u64)
}

pub(crate) fn read_mem(pid: i32, addr: u64, len: usize) -> Result<Vec<u8>, String> {
    let mut out = vec![0u8; len];
    let req = MemRequest {
        pid,
        flags: 0,
        addr,
        buf: out.as_mut_ptr() as u64,
        len: len as u64,
    };
    let rc = kpm_call(CMD_READ_MEM, &req as *const MemRequest as u64);
    if rc > 0 {
        out.truncate(rc as usize);
        return Ok(out);
    }
    let f = fs::File::open(format!("/proc/{}/mem", pid))
        .map_err(|e| format!("read_mem failed (kpm={}, proc={})", rc, e))?;
    f.read_exact_at(&mut out, addr)
        .map_err(|e| format!("read_mem pread failed: {}", e))?;
    Ok(out)
}

pub(crate) fn write_mem(pid: i32, addr: u64, data: &[u8]) -> Result<usize, String> {
    let req = MemRequest {
        pid,
        flags: 0,
        addr,
        buf: data.as_ptr() as u64,
        len: data.len() as u64,
    };
    let rc = kpm_call(CMD_WRITE_MEM, &req as *const MemRequest as u64);
    if rc > 0 {
        return Ok(rc as usize);
    }
    let f = fs::OpenOptions::new()
        .write(true)
        .open(format!("/proc/{}/mem", pid))
        .map_err(|e| format!("write_mem failed (kpm={}, proc={})", rc, e))?;
    f.write_all_at(data, addr)
        .map_err(|e| format!("write_mem pwrite failed: {}", e))?;
    Ok(data.len())
}

pub(crate) fn find_pid(pkg: &str) -> Result<i32, String> {
    let entries = fs::read_dir("/proc").map_err(|e| format!("failed to read /proc: {}", e))?;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(s) = name.to_str() else { continue };
        let Ok(pid) = s.parse::<i32>() else { continue };
        let Ok(cmd) = fs::read(entry.path().join("cmdline")) else { continue };
        let proc_name = cmd.split(|&b| b == 0).next().unwrap_or(&[]);
        if proc_name == pkg.as_bytes() {
            return Ok(pid);
        }
    }
    Err(format!("process {} not running", pkg))
}

pub(crate) fn find_module_base(pid: i32, lib: &str) -> Result<u64, String> {
    let maps = fs::read_to_string(format!("/proc/{}/maps", pid))
        .map_err(|e| format!("failed to read maps: {}", e))?;
    let mut last_zero_base: Option<u64> = None;
    for line in maps.lines() {
        if !line.contains(lib) {
            continue;
        }
        let mut cols = line.split_whitespace();
        let Some(range) = cols.next() else { continue };
        let Some(perms) = cols.next() else { continue };
        let Some(offset_str) = cols.next() else { continue };
        let Some(start_str) = range.split('-').next() else { continue };
        let Ok(start) = u64::from_str_radix(start_str, 16) else { continue };
        let Ok(offset) = u64::from_str_radix(offset_str, 16) else { continue };

        if offset == 0 {
            last_zero_base = Some(start);
        }
        if perms.contains('x') {
            if let Some(base) = last_zero_base {
                return Ok(base);
            }
            return Ok(start);
        }
    }
    if let Some(base) = last_zero_base {
        return Ok(base);
    }
    Err(format!("module {} not found in pid {}", lib, pid))
}

fn parse_hex_bytes(hex_str: &str) -> Result<Vec<u8>, String> {
    let clean = hex_str.trim().replace(' ', "");
    if clean.is_empty() || clean.len() % 2 != 0 {
        return Err("hex_bytes must be non-empty even length".to_string());
    }
    let mut out = Vec::with_capacity(clean.len() / 2);
    for i in (0..clean.len()).step_by(2) {
        let b = u8::from_str_radix(&clean[i..i + 2], 16).map_err(|_| "invalid hex byte")?;
        out.push(b);
    }
    Ok(out)
}

fn apply_patches(pid: i32, conf_path: &str, restore: bool) -> Result<usize, String> {
    let content = fs::read_to_string(conf_path)
        .map_err(|e| format!("failed to read {}: {}", conf_path, e))?;
    let mut bases: std::collections::HashMap<String, u64> = std::collections::HashMap::new();
    let mut applied = 0usize;
    for (idx, raw_line) in content.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = line.split(':').collect();
        if parts.len() < 3 || parts.len() > 5 {
            return Err(format!("invalid patch line {}: {}", idx + 1, line));
        }
        let lib = parts[0].trim();
        let off = u64::from_str_radix(parts[1].trim().trim_start_matches("0x"), 16)
            .map_err(|_| format!("invalid offset at line {}", idx + 1))?;
        let patch_bytes = parse_hex_bytes(parts[2])?;
        let expected_bytes = if parts.len() >= 4 && !parts[3].trim().is_empty() {
            Some(parse_hex_bytes(parts[3])?)
        } else {
            None
        };

        let base = match bases.get(lib) {
            Some(&b) => b,
            None => {
                let b = find_module_base(pid, lib)?;
                bases.insert(lib.to_string(), b);
                b
            }
        };
        let target = base.checked_add(off).ok_or("address overflow")?;

        if restore {
            let Some(orig) = expected_bytes else {
                continue;
            };
            let cur = read_mem(pid, target, orig.len())?;
            if cur == orig {
                continue;
            }
            if cur != patch_bytes {
                return Err(format!("unexpected bytes at {}:0x{:x}, skipping restore", lib, off));
            }
            write_mem(pid, target, &orig)?;
            println!("restored {}:0x{:x} ({} bytes)", lib, off, orig.len());
            applied += 1;
        } else {
            if let Some(ref orig) = expected_bytes {
                if orig.len() != patch_bytes.len() {
                    return Err(format!("length mismatch at line {}", idx + 1));
                }
                let cur = read_mem(pid, target, orig.len())?;
                if cur == patch_bytes {
                    println!("already patched {}:0x{:x}", lib, off);
                    applied += 1;
                    continue;
                }
                if cur != *orig {
                    return Err(format!(
                        "prologue mismatch at {}:0x{:x} (expected {:02x?}, got {:02x?})",
                        lib, off, orig, cur
                    ));
                }
            }
            write_mem(pid, target, &patch_bytes)?;
            println!("patched {}:0x{:x} ({} bytes)", lib, off, patch_bytes.len());
            applied += 1;
        }
    }
    Ok(applied)
}

pub(crate) fn find_unity_tid(pid: i32) -> i32 {
    let task_dir = format!("/proc/{}/task", pid);
    if let Ok(entries) = fs::read_dir(&task_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(s) = name.to_str() else { continue };
            let Ok(tid) = s.parse::<i32>() else { continue };
            if let Ok(comm) = fs::read_to_string(entry.path().join("comm")) {
                if comm.trim() == "UnityMain" {
                    return tid;
                }
            }
        }
    }
    pid
}

fn parse_hwbp_mode(spec: &str) -> Result<(u32, u64), String> {
    let s = spec.trim();
    if s == "ret" {
        return Ok((0, 0));
    }
    if let Some(rest) = s.strip_prefix("f32=") {
        let f: f32 = rest.parse().map_err(|_| format!("invalid f32 value: {}", rest))?;
        return Ok((1, f.to_bits() as u64));
    }
    if let Some(rest) = s.strip_prefix("u64=") {
        let v = u64::from_str_radix(rest.trim_start_matches("0x"), 16)
            .or_else(|_| rest.parse::<u64>())
            .map_err(|_| format!("invalid u64 value: {}", rest))?;
        return Ok((2, v));
    }
    if let Some(rest) = s.strip_prefix("add_s1=") {
        let f: f32 = rest.parse().map_err(|_| format!("invalid f32 value: {}", rest))?;
        return Ok((3, f.to_bits() as u64));
    }
    if s == "skip4" {
        return Ok((4, 0));
    }
    Err(format!("unknown hwbp mode: {}", s))
}

fn apply_hwbp_patches(pid: i32, conf_path: &str) -> Result<usize, String> {
    let caps = kpm_call(CMD_HWBP_CAPS, 0);
    if caps <= 0 {
        return Err(format!("hwbp caps unavailable (rc={})", caps));
    }
    let tid = find_unity_tid(pid);
    let _ = kpm_call(CMD_HWBP_CLEAR, 0);

    let content = fs::read_to_string(conf_path)
        .map_err(|e| format!("failed to read {}: {}", conf_path, e))?;
    let mut bases: std::collections::HashMap<String, u64> = std::collections::HashMap::new();
    let mut installed = 0usize;

    for (idx, raw_line) in content.lines().enumerate() {
        if installed >= caps as usize {
            break;
        }
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = line.split(':').collect();
        if parts.len() < 5 {
            continue;
        }
        let lib = parts[0].trim();
        let off = u64::from_str_radix(parts[1].trim().trim_start_matches("0x"), 16)
            .map_err(|_| format!("invalid offset at line {}", idx + 1))?;
        let expected_bytes = parse_hex_bytes(parts[3])?;
        let (mode, val_bits) = parse_hwbp_mode(parts[4])?;

        let base = match bases.get(lib) {
            Some(&b) => b,
            None => {
                let b = find_module_base(pid, lib)?;
                bases.insert(lib.to_string(), b);
                b
            }
        };
        let target = base.checked_add(off).ok_or("address overflow")?;
        let cur = read_mem(pid, target, expected_bytes.len())?;
        if cur != expected_bytes {
            return Err(format!(
                "prologue mismatch at {}:0x{:x} (expected {:02x?}, got {:02x?})",
                lib, off, expected_bytes, cur
            ));
        }

        let req = HwbpRequest {
            tid,
            mode,
            addr: target,
            val_bits,
        };
        let rc = kpm_call(CMD_HWBP_ADD, &req as *const HwbpRequest as u64);
        if rc < 0 {
            return Err(format!("hwbp add failed at {}:0x{:x} (rc={})", lib, off, rc));
        }
        println!("hwbp[{}] tid={} {}:0x{:x} mode={}", rc, tid, lib, off, parts[4].trim());
        installed += 1;
    }
    Ok(installed)
}

fn run() -> Result<(), String> {
    let args: Vec<String> = env::args().collect();
    let Some(cmd) = args.get(1).map(String::as_str) else {
        return Err("Usage: invisiblex <probe|status|pid <pkg>|base <pid> <lib>|read <pid> <hex_addr> <len>|write <pid> <hex_addr> <hex_bytes>|apply <pid> <patches.conf>|restore <pid> <patches.conf>|hwbp-caps|hwbp-apply <pid> <patches.conf>|hwbp-clear|hwbp-stat>".to_string());
    };

    match cmd {
        "probe" => {
            let ver = probe()?;
            println!("ok version=0x{:x}", ver);
            Ok(())
        }
        "status" => {
            let _ = probe()?;
            let st = kpm_call(CMD_STATUS, 0);
            println!("kver=0x{:x} fsnotify={}", (st >> 8) & 0xffffff, st & 1);
            Ok(())
        }
        "pid" => {
            let pkg = args.get(2).ok_or("missing package name")?;
            let pid = find_pid(pkg)?;
            println!("{}", pid);
            Ok(())
        }
        "base" => {
            let pid: i32 = args.get(2).ok_or("missing pid")?.parse().map_err(|_| "invalid pid")?;
            let lib = args.get(3).ok_or("missing lib")?;
            let base = find_module_base(pid, lib)?;
            println!("0x{:x}", base);
            Ok(())
        }
        "read" => {
            let _ = probe()?;
            let pid: i32 = args.get(2).ok_or("missing pid")?.parse().map_err(|_| "invalid pid")?;
            let addr = u64::from_str_radix(args.get(3).ok_or("missing addr")?.trim_start_matches("0x"), 16)
                .map_err(|_| "invalid hex addr")?;
            let len: usize = args.get(4).ok_or("missing len")?.parse().map_err(|_| "invalid len")?;
            let bytes = read_mem(pid, addr, len)?;
            for b in bytes {
                print!("{:02x}", b);
            }
            println!();
            Ok(())
        }
        "write" => {
            let _ = probe()?;
            let pid: i32 = args.get(2).ok_or("missing pid")?.parse().map_err(|_| "invalid pid")?;
            let addr = u64::from_str_radix(args.get(3).ok_or("missing addr")?.trim_start_matches("0x"), 16)
                .map_err(|_| "invalid hex addr")?;
            let data = parse_hex_bytes(args.get(4).ok_or("missing hex_bytes")?)?;
            let n = write_mem(pid, addr, &data)?;
            println!("wrote {} bytes", n);
            Ok(())
        }
        "apply" => {
            let _ = probe()?;
            let pid: i32 = args.get(2).ok_or("missing pid")?.parse().map_err(|_| "invalid pid")?;
            let conf = args.get(3).ok_or("missing patches.conf path")?;
            let n = apply_patches(pid, conf, false)?;
            println!("applied {} patch(es)", n);
            Ok(())
        }
        "restore" => {
            let _ = probe()?;
            let pid: i32 = args.get(2).ok_or("missing pid")?.parse().map_err(|_| "invalid pid")?;
            let conf = args.get(3).ok_or("missing patches.conf path")?;
            let n = apply_patches(pid, conf, true)?;
            println!("restored {} patch(es)", n);
            Ok(())
        }
        "hwbp-caps" => {
            let _ = probe()?;
            let caps = kpm_call(CMD_HWBP_CAPS, 0);
            println!("brp_slots={}", caps);
            Ok(())
        }
        "hwbp-apply" => {
            let _ = probe()?;
            let pid: i32 = args.get(2).ok_or("missing pid")?.parse().map_err(|_| "invalid pid")?;
            let conf = args.get(3).ok_or("missing patches.conf path")?;
            let n = apply_hwbp_patches(pid, conf)?;
            println!("armed {} hwbp(s)", n);
            Ok(())
        }
        "hwbp-clear" => {
            let _ = probe()?;
            let _ = kpm_call(CMD_HWBP_CLEAR, 0);
            println!("cleared hwbps");
            Ok(())
        }
        "hwbp-stat" => {
            let _ = probe()?;
            let hits = kpm_call(CMD_HWBP_STAT, 0);
            println!("hwbp_hits={}", hits);
            Ok(())
        }
        "server" => {
            let port: u16 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(27015);
            engine::run_server(port)
        }
        other => Err(format!("unknown command: {}", other)),
    }
}

fn main() {
    if let Err(e) = run() {
        eprintln!("{}", e);
        process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn magic_constant_matches_ascii() {
        assert_eq!(super::IVX_MAGIC.to_be_bytes()[4..], *b"IVXP");
    }

    #[test]
    fn hex_parser_accepts_spaced_bytes() {
        assert_eq!(super::parse_hex_bytes("00 00 80 d2 c0 03 5f d6").unwrap(), vec![0x00, 0x00, 0x80, 0xd2, 0xc0, 0x03, 0x5f, 0xd6]);
    }
}
