use std::thread;
use std::time::Duration;

use crate::{find_module_base, read_mem, write_mem};

// Free Fire India 1.135.1 (versionCode 2019121492) - libil2cpp.so RVAs and offsets
const UICONTEXT_GET_INSTANCE_METHODINFO_RVA: u64 = 0x0a448748;

const METHODINFO_KLASS_OFF: u64 = 0x20;
const CLASS_NAME_OFF: u64 = 0x10;
const CLASS_STATIC_FIELDS_OFF: u64 = 0xb8;
const UICONTEXT_MODELS_DICT_OFF: u64 = 0x18;

const DICT_ENTRIES_OFF: u64 = 0x18;
const DICT_COUNT_OFF: u64 = 0x20;
const ARRAY_LEN_OFF: u64 = 0x18;
const ARRAY_DATA_OFF: u64 = 0x20;
const DICT_ENTRY_STRIDE: usize = 0x18;

const UIMODEL_USER_COINS_OFF: u64 = 0x70;
const UIMODEL_USER_GEMS_OFF: u64 = 0x74;

const MAX_MODELS: usize = 512;

fn is_valid_ptr(p: u64) -> bool {
    p >= 0x10000 && p <= 0x0000_ffff_ffff_ffff && (p & 3) == 0
}

fn read_u64(pid: i32, addr: u64) -> Result<u64, String> {
    let b = read_mem(pid, addr, 8)?;
    Ok(u64::from_le_bytes(b.try_into().map_err(|_| "short u64")?))
}

fn read_u32(pid: i32, addr: u64) -> Result<u32, String> {
    let b = read_mem(pid, addr, 4)?;
    Ok(u32::from_le_bytes(b.try_into().map_err(|_| "short u32")?))
}

fn read_i32(pid: i32, addr: u64) -> Result<i32, String> {
    let b = read_mem(pid, addr, 4)?;
    Ok(i32::from_le_bytes(b.try_into().map_err(|_| "short i32")?))
}

fn write_i32(pid: i32, addr: u64, val: i32) -> Result<(), String> {
    write_mem(pid, addr, &val.to_le_bytes())?;
    Ok(())
}

pub fn find_ui_model_user(pid: i32, il2cpp_base: u64) -> Option<u64> {
    let got_method = read_u64(pid, il2cpp_base + UICONTEXT_GET_INSTANCE_METHODINFO_RVA).ok()?;
    if !is_valid_ptr(got_method) {
        return None;
    }
    let method_info = read_u64(pid, got_method).ok()?;
    if !is_valid_ptr(method_info) {
        return None;
    }
    let singleton_cls = read_u64(pid, method_info + METHODINFO_KLASS_OFF).ok()?;
    if !is_valid_ptr(singleton_cls) {
        return None;
    }
    let static_fields = read_u64(pid, singleton_cls + CLASS_STATIC_FIELDS_OFF).ok()?;
    if !is_valid_ptr(static_fields) {
        return None;
    }
    let ui_context = read_u64(pid, static_fields).ok()?;
    if !is_valid_ptr(ui_context) {
        return None;
    }
    let models_dict = read_u64(pid, ui_context + UICONTEXT_MODELS_DICT_OFF).ok()?;
    if !is_valid_ptr(models_dict) {
        return None;
    }

    let entries = read_u64(pid, models_dict + DICT_ENTRIES_OFF).ok()?;
    let count = read_i32(pid, models_dict + DICT_COUNT_OFF).ok()?;
    if !is_valid_ptr(entries) || count <= 0 {
        return None;
    }
    let arr_len = read_u32(pid, entries + ARRAY_LEN_OFF).ok()?;
    let n = (count as usize).min(arr_len as usize).min(MAX_MODELS);
    let raw = read_mem(pid, entries + ARRAY_DATA_OFF, n * DICT_ENTRY_STRIDE).ok()?;

    for i in 0..n {
        let off = i * DICT_ENTRY_STRIDE;
        let hash = i32::from_le_bytes([raw[off], raw[off + 1], raw[off + 2], raw[off + 3]]);
        if hash < 0 {
            continue;
        }
        let val = u64::from_le_bytes([
            raw[off + 16],
            raw[off + 17],
            raw[off + 18],
            raw[off + 19],
            raw[off + 20],
            raw[off + 21],
            raw[off + 22],
            raw[off + 23],
        ]);
        if !is_valid_ptr(val) {
            continue;
        }
        let Ok(klass) = read_u64(pid, val) else { continue };
        if !is_valid_ptr(klass) {
            continue;
        }
        let Ok(name_ptr) = read_u64(pid, klass + CLASS_NAME_OFF) else { continue };
        if !is_valid_ptr(name_ptr) {
            continue;
        }
        if let Ok(name_bytes) = read_mem(pid, name_ptr, 12) {
            if name_bytes == *b"UIModelUser\0" {
                return Some(val);
            }
        }
    }
    None
}

pub fn run_currency(pid: i32, amount: i32, watch: bool) -> Result<(), String> {
    let base = find_module_base(pid, "libil2cpp.so")?;
    let user_model = find_ui_model_user(pid, base)
        .ok_or_else(|| "UIModelUser not found in UIContext".to_string())?;
    let prev_coins = read_i32(pid, user_model + UIMODEL_USER_COINS_OFF).unwrap_or(-1);
    let prev_gems = read_i32(pid, user_model + UIMODEL_USER_GEMS_OFF).unwrap_or(-1);
    write_i32(pid, user_model + UIMODEL_USER_COINS_OFF, amount)?;
    write_i32(pid, user_model + UIMODEL_USER_GEMS_OFF, amount)?;
    println!(
        "ui_model_user=0x{:x} coins: {} -> {} gems: {} -> {}",
        user_model, prev_coins, amount, prev_gems, amount
    );

    if !watch {
        return Ok(());
    }

    loop {
        thread::sleep(Duration::from_millis(250));
        if read_u32(pid, base).is_err() {
            return Ok(());
        }
        if let Some(um) = find_ui_model_user(pid, base) {
            if read_i32(pid, um + UIMODEL_USER_COINS_OFF).unwrap_or(amount) != amount {
                let _ = write_i32(pid, um + UIMODEL_USER_COINS_OFF, amount);
            }
            if read_i32(pid, um + UIMODEL_USER_GEMS_OFF).unwrap_or(amount) != amount {
                let _ = write_i32(pid, um + UIMODEL_USER_GEMS_OFF, amount);
            }
        }
    }
}
