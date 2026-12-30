use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::OpenOptionsExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::{
    find_module_base, find_pid, find_unity_tid, kpm_call, probe, read_mem, write_mem,
    CMD_HWBP_ADD, CMD_HWBP_CAPS, CMD_HWBP_CLEAR, HwbpRequest,
};

// Free Fire India 1.135.1 (versionCode 2019121492)
const PKG_NAME: &str = "com.garena.game.ffi";

const MATCH_GAME_TYPEINFO_RVA: u64 = 0x0a447e28;
const CLASS_STATIC_FIELDS_OFF: u64 = 0xb8;
const MATCH_GAME_MATCH_OFF: u64 = 0x90;
const MATCH_GAME_FOLLOW_CAM_OFF: u64 = 0xe0;
const FOLLOW_CAM_CAMERA_OFF: u64 = 0x20;

const MATCH_LOCAL_PLAYER_OFF: u64 = 0xd8;
const MATCH_PLAYERS_DICT_OFF: u64 = 0x148;

const DICT_ENTRIES_OFF: u64 = 0x18;
const DICT_COUNT_OFF: u64 = 0x20;
const ARRAY_LEN_OFF: u64 = 0x18;
const ARRAY_DATA_OFF: u64 = 0x20;
const DICT_ENTRY_STRIDE: usize = 0x18;

const ATTACKABLE_IS_DEAD_OFF: u64 = 0x7c;
const PLAYER_NICKNAME_OFF: u64 = 0x508;
const PLAYER_AIM_ROTATION_OFF: u64 = 0x68c;
const PLAYER_HEAD_TF_OFF: u64 = 0x720;
const PLAYER_HIP_TF_OFF: u64 = 0x728;

const IL2CPP_STR_LEN_OFF: u64 = 0x10;
const IL2CPP_STR_CHARS_OFF: u64 = 0x14;

// UnityEngine (libunity.so) offsets
const UNITY_COMP_CACHED_PTR_OFF: u64 = 0x10;
const UNITY_COMP_GO_OFF: u64 = 0x30;
const UNITY_GO_COMPS_OFF: u64 = 0x30;
const UNITY_COMPS_TRANSFORM_OFF: u64 = 0x8;
const UNITY_CAM_WORLD_TO_CAM_OFF: u64 = 0x80;
const UNITY_CAM_PROJ_OFF: u64 = 0xc0;
const UNITY_TF_ACCESS_OFF: u64 = 0x38;
const UNITY_TF_INDEX_OFF: u64 = 0x40;
const UNITY_TA_MATRICES_OFF: u64 = 0x18;
const UNITY_TA_PARENTS_OFF: u64 = 0x20;
const UNITY_TMATRIX_STRIDE: u64 = 0x30;

// Verified No Recoil patches (Simple & Scope)
const NO_RECOIL_PATCHES: [(u64, [u8; 4]); 2] = [
    (0x074a7bd8, [0xED, 0x33, 0xBB, 0x6D]),
    (0x077ba3a4, [0xEB, 0x2B, 0xBC, 0x6D]),
];

const MAX_PLAYERS: usize = 64;
const MAX_TF_DEPTH: usize = 32;

#[derive(Clone)]
pub struct NpcEntry {
    pub sx: f32,
    pub sy: f32,
    pub head_sx: f32,
    pub head_sy: f32,
    pub dist: f32,
    pub name: String,
}

pub struct SharedState {
    pub menu_open: bool,
    pub no_recoil: bool,
    pub aimbot: bool,
    pub hs_rate: u32,
    pub esp_loc: bool,
    pub esp_name: bool,
    pub screen_w: f32,
    pub screen_h: f32,
    pub kpm_active: bool,
    pub target_pid: i32,
    pub working_patches: usize,
    pub npcs: Vec<NpcEntry>,
}

impl Default for SharedState {
    fn default() -> Self {
        Self {
            menu_open: true,
            no_recoil: false,
            aimbot: false,
            hs_rate: 70,
            esp_loc: false,
            esp_name: false,
            screen_w: 1080.0,
            screen_h: 2400.0,
            kpm_active: false,
            target_pid: 0,
            working_patches: 0,
            npcs: Vec::new(),
        }
    }
}

fn is_valid_ptr(p: u64) -> bool {
    p >= 0x10000 && p <= 0x0000_ffff_ffff_ffff && (p & 3) == 0
}

fn is_finite_vec3(v: [f32; 3]) -> bool {
    v.iter().all(|x| x.is_finite() && x.abs() < 1.0e5)
}

fn is_valid_quat(q: [f32; 4]) -> bool {
    if !q.iter().all(|x| x.is_finite()) {
        return false;
    }
    let n2 = q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3];
    (0.5..=1.5).contains(&n2)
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

fn read_u8(pid: i32, addr: u64) -> Result<u8, String> {
    let b = read_mem(pid, addr, 1)?;
    Ok(b[0])
}

fn read_mat4(pid: i32, addr: u64) -> Option<[f32; 16]> {
    let b = read_mem(pid, addr, 64).ok()?;
    if b.len() < 64 {
        return None;
    }
    let mut m = [0.0f32; 16];
    for i in 0..16 {
        let v = f32::from_le_bytes([b[i * 4], b[i * 4 + 1], b[i * 4 + 2], b[i * 4 + 3]]);
        if !v.is_finite() {
            return None;
        }
        m[i] = v;
    }
    Some(m)
}

fn read_quat(pid: i32, addr: u64) -> Option<[f32; 4]> {
    let b = read_mem(pid, addr, 16).ok()?;
    if b.len() < 16 {
        return None;
    }
    let q = [
        f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        f32::from_le_bytes([b[4], b[5], b[6], b[7]]),
        f32::from_le_bytes([b[8], b[9], b[10], b[11]]),
        f32::from_le_bytes([b[12], b[13], b[14], b[15]]),
    ];
    if is_valid_quat(q) {
        Some(q)
    } else {
        None
    }
}

fn write_quat(pid: i32, addr: u64, q: [f32; 4]) -> Result<(), String> {
    let mut buf = [0u8; 16];
    for (i, v) in q.iter().enumerate() {
        buf[i * 4..(i + 1) * 4].copy_from_slice(&v.to_le_bytes());
    }
    write_mem(pid, addr, &buf)?;
    Ok(())
}

fn read_il2cpp_string(pid: i32, str_ptr: u64) -> Option<String> {
    if !is_valid_ptr(str_ptr) {
        return None;
    }
    let len = read_i32(pid, str_ptr + IL2CPP_STR_LEN_OFF).ok()?;
    if len <= 0 || len > 48 {
        return None;
    }
    let raw = read_mem(pid, str_ptr + IL2CPP_STR_CHARS_OFF, (len as usize) * 2).ok()?;
    let units: Vec<u16> = raw
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    let s = String::from_utf16_lossy(&units);
    let clean: String = s
        .chars()
        .filter(|c| !c.is_control() && *c != '|')
        .collect();
    if clean.is_empty() {
        None
    } else {
        Some(clean)
    }
}

pub fn quat_rotate_vec3(q: [f32; 4], v: [f32; 3]) -> [f32; 3] {
    let [qx, qy, qz, qw] = q;
    let tx = 2.0 * (qy * v[2] - qz * v[1]);
    let ty = 2.0 * (qz * v[0] - qx * v[2]);
    let tz = 2.0 * (qx * v[1] - qy * v[0]);
    [
        v[0] + qw * tx + (qy * tz - qz * ty),
        v[1] + qw * ty + (qz * tx - qx * tz),
        v[2] + qw * tz + (qx * ty - qy * tx),
    ]
}

pub fn quat_normalize(q: [f32; 4]) -> [f32; 4] {
    let len = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    if len < 1.0e-6 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    [q[0] / len, q[1] / len, q[2] / len, q[3] / len]
}

pub fn look_rotation(forward: [f32; 3]) -> Option<[f32; 4]> {
    let flen = (forward[0] * forward[0] + forward[1] * forward[1] + forward[2] * forward[2]).sqrt();
    if !flen.is_finite() || flen < 1.0e-6 {
        return None;
    }
    let f = [forward[0] / flen, forward[1] / flen, forward[2] / flen];
    let up = if f[1].abs() > 0.999 {
        [0.0f32, 0.0, 1.0]
    } else {
        [0.0f32, 1.0, 0.0]
    };

    let rx = up[1] * f[2] - up[2] * f[1];
    let ry = up[2] * f[0] - up[0] * f[2];
    let rz = up[0] * f[1] - up[1] * f[0];
    let rlen = (rx * rx + ry * ry + rz * rz).sqrt();
    if rlen < 1.0e-6 {
        return None;
    }
    let r = [rx / rlen, ry / rlen, rz / rlen];
    let u = [
        f[1] * r[2] - f[2] * r[1],
        f[2] * r[0] - f[0] * r[2],
        f[0] * r[1] - f[1] * r[0],
    ];

    let trace = r[0] + u[1] + f[2];
    let q = if trace > 0.0 {
        let s = (trace + 1.0).sqrt() * 2.0;
        [
            (u[2] - f[1]) / s,
            (f[0] - r[2]) / s,
            (r[1] - u[0]) / s,
            0.25 * s,
        ]
    } else if r[0] > u[1] && r[0] > f[2] {
        let s = (1.0 + r[0] - u[1] - f[2]).sqrt() * 2.0;
        [
            0.25 * s,
            (r[1] + u[0]) / s,
            (f[0] + r[2]) / s,
            (u[2] - f[1]) / s,
        ]
    } else if u[1] > f[2] {
        let s = (1.0 + u[1] - r[0] - f[2]).sqrt() * 2.0;
        [
            (r[1] + u[0]) / s,
            0.25 * s,
            (u[2] + f[1]) / s,
            (f[0] - r[2]) / s,
        ]
    } else {
        let s = (1.0 + f[2] - r[0] - u[1]).sqrt() * 2.0;
        [
            (f[0] + r[2]) / s,
            (u[2] + f[1]) / s,
            0.25 * s,
            (r[1] - u[0]) / s,
        ]
    };
    Some(quat_normalize(q))
}

pub fn quat_slerp(a: [f32; 4], mut b: [f32; 4], t: f32) -> [f32; 4] {
    let t = t.clamp(0.0, 1.0);
    let mut dot = a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3];
    if dot < 0.0 {
        dot = -dot;
        b = [-b[0], -b[1], -b[2], -b[3]];
    }
    if dot > 0.9995 {
        return quat_normalize([
            a[0] + t * (b[0] - a[0]),
            a[1] + t * (b[1] - a[1]),
            a[2] + t * (b[2] - a[2]),
            a[3] + t * (b[3] - a[3]),
        ]);
    }
    let theta_0 = dot.clamp(-1.0, 1.0).acos();
    let theta = theta_0 * t;
    let sin_theta = theta.sin();
    let sin_theta_0 = theta_0.sin();
    let s0 = theta.cos() - dot * sin_theta / sin_theta_0;
    let s1 = sin_theta / sin_theta_0;
    quat_normalize([
        s0 * a[0] + s1 * b[0],
        s0 * a[1] + s1 * b[1],
        s0 * a[2] + s1 * b[2],
        s0 * a[3] + s1 * b[3],
    ])
}

pub fn quat_angle_deg(a: [f32; 4], b: [f32; 4]) -> f32 {
    let dot = (a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3])
        .abs()
        .min(1.0);
    2.0 * dot.acos().to_degrees()
}

pub fn mat4_mul_col(a: &[f32; 16], b: &[f32; 16]) -> [f32; 16] {
    let mut out = [0.0f32; 16];
    for col in 0..4 {
        for row in 0..4 {
            out[col * 4 + row] = a[0 * 4 + row] * b[col * 4 + 0]
                + a[1 * 4 + row] * b[col * 4 + 1]
                + a[2 * 4 + row] * b[col * 4 + 2]
                + a[3 * 4 + row] * b[col * 4 + 3];
        }
    }
    out
}

pub fn world_to_screen(vp: &[f32; 16], world: [f32; 3], w: f32, h: f32) -> Option<[f32; 2]> {
    let cx = vp[0] * world[0] + vp[4] * world[1] + vp[8] * world[2] + vp[12];
    let cy = vp[1] * world[0] + vp[5] * world[1] + vp[9] * world[2] + vp[13];
    let cw = vp[3] * world[0] + vp[7] * world[1] + vp[11] * world[2] + vp[15];
    if !cw.is_finite() || cw < 0.05 {
        return None;
    }
    let ndc_x = cx / cw;
    let ndc_y = cy / cw;
    let sx = (ndc_x + 1.0) * 0.5 * w;
    let sy = (1.0 - ndc_y) * 0.5 * h;
    if sx.is_finite() && sy.is_finite() {
        Some([sx, sy])
    } else {
        None
    }
}

fn read_native_transform_pos(pid: i32, native_tf: u64) -> Option<[f32; 3]> {
    if !is_valid_ptr(native_tf) {
        return None;
    }
    let tr_access = read_u64(pid, native_tf + UNITY_TF_ACCESS_OFF).ok()?;
    let idx = read_i32(pid, native_tf + UNITY_TF_INDEX_OFF).ok()?;
    if !is_valid_ptr(tr_access) || idx < 0 || idx >= 4096 {
        return None;
    }
    let matrices = read_u64(pid, tr_access + UNITY_TA_MATRICES_OFF).ok()?;
    let parents = read_u64(pid, tr_access + UNITY_TA_PARENTS_OFF).ok()?;
    if !is_valid_ptr(matrices) || !is_valid_ptr(parents) {
        return None;
    }

    let m0 = read_mem(pid, matrices + (idx as u64) * UNITY_TMATRIX_STRIDE, 12).ok()?;
    let mut pos = [
        f32::from_le_bytes([m0[0], m0[1], m0[2], m0[3]]),
        f32::from_le_bytes([m0[4], m0[5], m0[6], m0[7]]),
        f32::from_le_bytes([m0[8], m0[9], m0[10], m0[11]]),
    ];
    let mut parent = read_i32(pid, parents + (idx as u64) * 4).ok()?;
    let mut depth = 0usize;
    while parent >= 0 && parent < 4096 && depth < MAX_TF_DEPTH {
        let mb = read_mem(pid, matrices + (parent as u64) * UNITY_TMATRIX_STRIDE, 48).ok()?;
        let t = [
            f32::from_le_bytes([mb[0], mb[1], mb[2], mb[3]]),
            f32::from_le_bytes([mb[4], mb[5], mb[6], mb[7]]),
            f32::from_le_bytes([mb[8], mb[9], mb[10], mb[11]]),
        ];
        let q = [
            f32::from_le_bytes([mb[16], mb[17], mb[18], mb[19]]),
            f32::from_le_bytes([mb[20], mb[21], mb[22], mb[23]]),
            f32::from_le_bytes([mb[24], mb[25], mb[26], mb[27]]),
            f32::from_le_bytes([mb[28], mb[29], mb[30], mb[31]]),
        ];
        let s = [
            f32::from_le_bytes([mb[32], mb[33], mb[34], mb[35]]),
            f32::from_le_bytes([mb[36], mb[37], mb[38], mb[39]]),
            f32::from_le_bytes([mb[40], mb[41], mb[42], mb[43]]),
        ];
        let scaled = [pos[0] * s[0], pos[1] * s[1], pos[2] * s[2]];
        let rot = quat_rotate_vec3(q, scaled);
        pos = [t[0] + rot[0], t[1] + rot[1], t[2] + rot[2]];
        parent = read_i32(pid, parents + (parent as u64) * 4).ok()?;
        depth += 1;
    }
    if is_finite_vec3(pos) {
        Some(pos)
    } else {
        None
    }
}

fn read_managed_transform_pos(pid: i32, managed_tf: u64) -> Option<[f32; 3]> {
    if !is_valid_ptr(managed_tf) {
        return None;
    }
    let native_tf = read_u64(pid, managed_tf + UNITY_COMP_CACHED_PTR_OFF).ok()?;
    read_native_transform_pos(pid, native_tf)
}

fn read_native_camera(pid: i32, match_game: u64) -> Option<u64> {
    let follow_cam = read_u64(pid, match_game + MATCH_GAME_FOLLOW_CAM_OFF).ok()?;
    if !is_valid_ptr(follow_cam) {
        return None;
    }
    let main_cam = read_u64(pid, follow_cam + FOLLOW_CAM_CAMERA_OFF).ok()?;
    if !is_valid_ptr(main_cam) {
        return None;
    }
    let native_cam = read_u64(pid, main_cam + UNITY_COMP_CACHED_PTR_OFF).ok()?;
    if is_valid_ptr(native_cam) {
        Some(native_cam)
    } else {
        None
    }
}

fn read_camera_pos(pid: i32, native_cam: u64) -> Option<[f32; 3]> {
    let native_go = read_u64(pid, native_cam + UNITY_COMP_GO_OFF).ok()?;
    if !is_valid_ptr(native_go) {
        return None;
    }
    let comp_list = read_u64(pid, native_go + UNITY_GO_COMPS_OFF).ok()?;
    if !is_valid_ptr(comp_list) {
        return None;
    }
    let cam_tf = read_u64(pid, comp_list + UNITY_COMPS_TRANSFORM_OFF).ok()?;
    read_native_transform_pos(pid, cam_tf)
}

fn resolve_match_game(pid: i32, il2cpp_base: u64) -> Option<u64> {
    let got = read_u64(pid, il2cpp_base + MATCH_GAME_TYPEINFO_RVA).ok()?;
    if !is_valid_ptr(got) {
        return None;
    }
    let cls = read_u64(pid, got).ok()?;
    if !is_valid_ptr(cls) {
        return None;
    }
    let static_fields = read_u64(pid, cls + CLASS_STATIC_FIELDS_OFF).ok()?;
    if !is_valid_ptr(static_fields) {
        return None;
    }
    let mg = read_u64(pid, static_fields).ok()?;
    if is_valid_ptr(mg) {
        Some(mg)
    } else {
        None
    }
}

fn set_no_recoil(pid: i32, base: u64, enable: bool) -> usize {
    let _ = kpm_call(CMD_HWBP_CLEAR, 0);
    if !enable || pid <= 0 || base == 0 {
        return 0;
    }
    if kpm_call(CMD_HWBP_CAPS, 0) <= 0 {
        return 0;
    }
    let tid = find_unity_tid(pid);
    let mut armed = 0usize;
    for (rva, expected) in NO_RECOIL_PATCHES {
        let target = match base.checked_add(rva) {
            Some(a) => a,
            None => continue,
        };
        let Ok(cur) = read_mem(pid, target, 4) else {
            continue;
        };
        if cur != expected {
            continue;
        }
        let req = HwbpRequest {
            tid,
            mode: 0,
            addr: target,
            val_bits: 0,
        };
        if kpm_call(CMD_HWBP_ADD, &req as *const HwbpRequest as u64) >= 0 {
            armed += 1;
        }
    }
    armed
}

fn handle_client(mut stream: TcpStream, state: &Arc<Mutex<SharedState>>, running: &Arc<AtomicBool>) {
    let Ok(cloned) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(cloned);
    let mut line = String::new();
    while running.load(Ordering::Relaxed) {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let cmd = line.trim();
        if cmd.is_empty() {
            continue;
        }
        let parts: Vec<&str> = cmd.split_whitespace().collect();
        match parts[0] {
            "SET" if parts.len() >= 3 => {
                let mut st = state.lock().unwrap();
                match parts[1] {
                    "no_recoil" => {
                        let on = parts[2] == "1";
                        if st.no_recoil != on {
                            st.no_recoil = on;
                            if st.target_pid > 0 {
                                if let Ok(base) = find_module_base(st.target_pid, "libil2cpp.so") {
                                    st.working_patches = set_no_recoil(st.target_pid, base, on);
                                }
                            } else {
                                st.working_patches = 0;
                            }
                        }
                    }
                    "aimbot" => st.aimbot = parts[2] == "1",
                    "menu" => st.menu_open = parts[2] == "1",
                    "hs_rate" => {
                        if let Ok(v) = parts[2].parse::<u32>() {
                            st.hs_rate = v.min(100);
                        }
                    }
                    "esp_loc" => st.esp_loc = parts[2] == "1",
                    "esp_name" => st.esp_name = parts[2] == "1",
                    "screen" if parts.len() >= 4 => {
                        if let (Ok(w), Ok(h)) = (parts[2].parse::<f32>(), parts[3].parse::<f32>()) {
                            if w > 0.0 && h > 0.0 {
                                st.screen_w = w;
                                st.screen_h = h;
                            }
                        }
                    }
                    _ => {}
                }
                let _ = writeln!(stream, "OK");
            }
            "GET" => {
                let st = state.lock().unwrap();
                let _ = writeln!(
                    stream,
                    "STATUS kpm={} pid={} patches={} menu={} no_recoil={} hs_rate={} aimbot={} esp_loc={} esp_name={}",
                    if st.kpm_active { 1 } else { 0 },
                    st.target_pid,
                    st.working_patches,
                    if st.menu_open { 1 } else { 0 },
                    if st.no_recoil { 1 } else { 0 },
                    st.hs_rate,
                    if st.aimbot { 1 } else { 0 },
                    if st.esp_loc { 1 } else { 0 },
                    if st.esp_name { 1 } else { 0 }
                );
                for npc in &st.npcs {
                    let _ = writeln!(
                        stream,
                        "NPC|{:.1}|{:.1}|{:.1}|{:.1}|{:.1}|{}",
                        npc.sx, npc.sy, npc.dist, npc.head_sx, npc.head_sy, npc.name
                    );
                }
                let _ = writeln!(stream, "END");
            }
            "EXIT" => {
                let _ = kpm_call(CMD_HWBP_CLEAR, 0);
                {
                    let mut st = state.lock().unwrap();
                    st.no_recoil = false;
                    st.aimbot = false;
                    st.esp_loc = false;
                    st.esp_name = false;
                    st.working_patches = 0;
                    st.npcs.clear();
                }
                let _ = writeln!(stream, "OK");
                running.store(false, Ordering::SeqCst);
                break;
            }
            _ => {
                let _ = writeln!(stream, "ERR");
            }
        }
    }
}

fn spawn_volume_up_watcher(state: Arc<Mutex<SharedState>>, running: Arc<AtomicBool>) {
    thread::spawn(move || {
        let mut files = Vec::new();
        if let Ok(entries) = fs::read_dir("/dev/input") {
            for entry in entries.flatten() {
                let name = entry.file_name();
                let Some(s) = name.to_str() else { continue };
                if !s.starts_with("event") {
                    continue;
                }
                if let Ok(f) = fs::OpenOptions::new()
                    .read(true)
                    .custom_flags(libc::O_NONBLOCK)
                    .open(entry.path())
                {
                    files.push(f);
                }
            }
        }
        let mut buf = [0u8; 24];
        while running.load(Ordering::Relaxed) {
            for f in &mut files {
                while f.read_exact(&mut buf).is_ok() {
                    let ev_type = u16::from_le_bytes([buf[16], buf[17]]);
                    let code = u16::from_le_bytes([buf[18], buf[19]]);
                    let value = i32::from_le_bytes([buf[20], buf[21], buf[22], buf[23]]);
                    if ev_type == 1 && code == 115 && value == 1 {
                        let mut st = state.lock().unwrap();
                        st.menu_open = !st.menu_open;
                    }
                }
            }
            thread::sleep(Duration::from_millis(25));
        }
    });
}

pub fn run_server(port: u16) -> Result<(), String> {
    let listener = TcpListener::bind(("127.0.0.1", port))
        .map_err(|e| format!("failed to bind 127.0.0.1:{}: {}", port, e))?;
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("set_nonblocking failed: {}", e))?;

    let state = Arc::new(Mutex::new(SharedState::default()));
    let running = Arc::new(AtomicBool::new(true));

    {
        let mut st = state.lock().unwrap();
        st.kpm_active = probe().is_ok();
    }

    spawn_volume_up_watcher(Arc::clone(&state), Arc::clone(&running));

    let state_worker = Arc::clone(&state);
    let running_worker = Arc::clone(&running);
    thread::spawn(move || {
        let mut cached_pid = 0i32;
        let mut cached_base = 0u64;
        let mut tick_count = 0u64;
        let mut last_pid_scan = Instant::now() - Duration::from_secs(5);

        while running_worker.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_millis(12));
            tick_count = tick_count.wrapping_add(1);

            if cached_pid <= 0 || read_u32(cached_pid, cached_base).is_err() {
                cached_pid = 0;
                cached_base = 0;
                if last_pid_scan.elapsed() >= Duration::from_secs(1) {
                    last_pid_scan = Instant::now();
                    if let Ok(p) = find_pid(PKG_NAME) {
                        if let Ok(b) = find_module_base(p, "libil2cpp.so") {
                            cached_pid = p;
                            cached_base = b;
                            let want_recoil = {
                                let mut st = state_worker.lock().unwrap();
                                st.target_pid = p;
                                st.kpm_active = probe().is_ok();
                                st.no_recoil
                            };
                            if want_recoil {
                                let n = set_no_recoil(p, b, true);
                                state_worker.lock().unwrap().working_patches = n;
                            }
                        }
                    } else {
                        let mut st = state_worker.lock().unwrap();
                        st.target_pid = 0;
                        st.working_patches = 0;
                        st.npcs.clear();
                    }
                }
                continue;
            }

            let (want_aimbot, hs_rate, want_esp, want_names, sw, sh) = {
                let st = state_worker.lock().unwrap();
                (
                    st.aimbot,
                    st.hs_rate,
                    st.esp_loc || st.esp_name,
                    st.esp_name,
                    st.screen_w,
                    st.screen_h,
                )
            };

            if !want_aimbot && !want_esp {
                state_worker.lock().unwrap().npcs.clear();
                thread::sleep(Duration::from_millis(60));
                continue;
            }

            let Some(mg) = resolve_match_game(cached_pid, cached_base) else {
                state_worker.lock().unwrap().npcs.clear();
                thread::sleep(Duration::from_millis(80));
                continue;
            };
            let Ok(match_ptr) = read_u64(cached_pid, mg + MATCH_GAME_MATCH_OFF) else {
                continue;
            };
            if !is_valid_ptr(match_ptr) {
                state_worker.lock().unwrap().npcs.clear();
                continue;
            }
            let Ok(local_player) = read_u64(cached_pid, match_ptr + MATCH_LOCAL_PLAYER_OFF) else {
                continue;
            };
            if !is_valid_ptr(local_player) {
                continue;
            }

            let native_cam = read_native_camera(cached_pid, mg);
            let vp = if want_esp {
                native_cam.and_then(|nc| {
                    let v = read_mat4(cached_pid, nc + UNITY_CAM_WORLD_TO_CAM_OFF)?;
                    let p = read_mat4(cached_pid, nc + UNITY_CAM_PROJ_OFF)?;
                    Some(mat4_mul_col(&p, &v))
                })
            } else {
                None
            };

            let origin = native_cam
                .and_then(|nc| read_camera_pos(cached_pid, nc))
                .or_else(|| {
                    read_u64(cached_pid, local_player + PLAYER_HEAD_TF_OFF)
                        .ok()
                        .and_then(|tf| read_managed_transform_pos(cached_pid, tf))
                });

            let Ok(dict) = read_u64(cached_pid, match_ptr + MATCH_PLAYERS_DICT_OFF) else {
                continue;
            };
            if !is_valid_ptr(dict) {
                continue;
            }
            let Ok(entries_arr) = read_u64(cached_pid, dict + DICT_ENTRIES_OFF) else {
                continue;
            };
            let Ok(count) = read_i32(cached_pid, dict + DICT_COUNT_OFF) else {
                continue;
            };
            if !is_valid_ptr(entries_arr) || count <= 0 {
                continue;
            }
            let Ok(arr_len) = read_u32(cached_pid, entries_arr + ARRAY_LEN_OFF) else {
                continue;
            };
            let n = (count as usize).min(arr_len as usize).min(MAX_PLAYERS);
            let Ok(raw_entries) =
                read_mem(cached_pid, entries_arr + ARRAY_DATA_OFF, n * DICT_ENTRY_STRIDE)
            else {
                continue;
            };

            let cur_rot = if want_aimbot {
                read_quat(cached_pid, local_player + PLAYER_AIM_ROTATION_OFF)
            } else {
                None
            };
            let local_alive =
                read_u8(cached_pid, local_player + ATTACKABLE_IS_DEAD_OFF).unwrap_or(1) == 0;

            let burst_idx = tick_count / 35;
            let use_head = hs_rate >= 100 || (hs_rate > 0 && ((burst_idx.wrapping_mul(37) % 100) < (hs_rate as u64)));
            let mut best_rot: Option<[f32; 4]> = None;
            let mut best_dist_sq = 250.0f32 * 250.0f32;
            let mut new_npcs = Vec::new();

            for i in 0..n {
                let off = i * DICT_ENTRY_STRIDE;
                let hash = i32::from_le_bytes([
                    raw_entries[off],
                    raw_entries[off + 1],
                    raw_entries[off + 2],
                    raw_entries[off + 3],
                ]);
                if hash < 0 {
                    continue;
                }
                let player = u64::from_le_bytes([
                    raw_entries[off + 16],
                    raw_entries[off + 17],
                    raw_entries[off + 18],
                    raw_entries[off + 19],
                    raw_entries[off + 20],
                    raw_entries[off + 21],
                    raw_entries[off + 22],
                    raw_entries[off + 23],
                ]);
                if !is_valid_ptr(player) || player == local_player {
                    continue;
                }
                if read_u8(cached_pid, player + ATTACKABLE_IS_DEAD_OFF).unwrap_or(1) != 0 {
                    continue;
                }

                let head_pos = read_u64(cached_pid, player + PLAYER_HEAD_TF_OFF)
                    .ok()
                    .and_then(|tf| read_managed_transform_pos(cached_pid, tf));
                let hip_pos = read_u64(cached_pid, player + PLAYER_HIP_TF_OFF)
                    .ok()
                    .and_then(|tf| read_managed_transform_pos(cached_pid, tf));

                if let (Some(orig), Some(hp)) = (origin, head_pos) {
                    let dx = hp[0] - orig[0];
                    let dy = hp[1] - orig[1];
                    let dz = hp[2] - orig[2];
                    let dist_sq = dx * dx + dy * dy + dz * dz;
                    let dist = dist_sq.sqrt();

                    if want_aimbot && local_alive && dist_sq >= 0.25 && dist_sq < best_dist_sq {
                        if let Some(cr) = cur_rot {
                            let target_pos = if use_head {
                                hp
                            } else if let Some(hip) = hip_pos {
                                [
                                    hip[0] + (hp[0] - hip[0]) * 0.55,
                                    hip[1] + (hp[1] - hip[1]) * 0.55,
                                    hip[2] + (hp[2] - hip[2]) * 0.55,
                                ]
                            } else {
                                [hp[0], hp[1] - 0.35, hp[2]]
                            };
                            let aim_dir = [
                                target_pos[0] - orig[0],
                                target_pos[1] - orig[1],
                                target_pos[2] - orig[2],
                            ];
                            if let Some(req_rot) = look_rotation(aim_dir) {
                                if quat_angle_deg(cr, req_rot) <= 35.0 {
                                    best_dist_sq = dist_sq;
                                    best_rot = Some(req_rot);
                                }
                            }
                        }
                    }

                    if let Some(ref m_vp) = vp {
                        let base_pos = hip_pos.unwrap_or([hp[0], hp[1] - 0.85, hp[2]]);
                        if let (Some(s_base), Some(s_head)) = (
                            world_to_screen(m_vp, base_pos, sw, sh),
                            world_to_screen(m_vp, hp, sw, sh),
                        ) {
                            let name = if want_names {
                                read_u64(cached_pid, player + PLAYER_NICKNAME_OFF)
                                    .ok()
                                    .and_then(|sp| read_il2cpp_string(cached_pid, sp))
                                    .unwrap_or_else(|| "Player".to_string())
                            } else {
                                String::new()
                            };
                            new_npcs.push(NpcEntry {
                                sx: s_base[0],
                                sy: s_base[1],
                                head_sx: s_head[0],
                                head_sy: s_head[1],
                                dist,
                                name,
                            });
                        }
                    }
                }
            }

            if want_aimbot && local_alive {
                if let (Some(cr), Some(target_rot)) = (cur_rot, best_rot) {
                    let next_rot = quat_slerp(cr, target_rot, 0.72);
                    let _ = write_quat(cached_pid, local_player + PLAYER_AIM_ROTATION_OFF, next_rot);
                }
            }

            if want_esp {
                state_worker.lock().unwrap().npcs = new_npcs;
            } else {
                state_worker.lock().unwrap().npcs.clear();
            }
        }
    });

    while running.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, _)) => {
                let st = Arc::clone(&state);
                let run = Arc::clone(&running);
                thread::spawn(move || handle_client(stream, &st, &run));
            }
            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(20));
            }
            Err(_) => break,
        }
    }

    let _ = kpm_call(CMD_HWBP_CLEAR, 0);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{look_rotation, mat4_mul_col, quat_angle_deg, quat_slerp, world_to_screen};

    #[test]
    fn look_rotation_forward_z_is_identity() {
        let q = look_rotation([0.0, 0.0, 1.0]).unwrap();
        assert!(quat_angle_deg(q, [0.0, 0.0, 0.0, 1.0]) < 1e-3);
    }

    #[test]
    fn slerp_midpoint_halves_angle() {
        let a = [0.0, 0.0, 0.0, 1.0];
        let b = look_rotation([1.0, 0.0, 0.0]).unwrap();
        let mid = quat_slerp(a, b, 0.5);
        assert!((quat_angle_deg(a, mid) - 45.0).abs() < 1e-2);
    }

    #[test]
    fn world_to_screen_center_maps_to_half_viewport() {
        let id = [
            1.0, 0.0, 0.0, 0.0,
            0.0, 1.0, 0.0, 0.0,
            0.0, 0.0, 1.0, 0.0,
            0.0, 0.0, 0.0, 1.0,
        ];
        let vp = mat4_mul_col(&id, &id);
        let p = world_to_screen(&vp, [0.0, 0.0, 0.5], 1080.0, 2400.0).unwrap();
        assert!((p[0] - 540.0).abs() < 1e-3);
        assert!((p[1] - 1200.0).abs() < 1e-3);
    }
}
