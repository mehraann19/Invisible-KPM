use std::thread;
use std::time::Duration;

use crate::{find_module_base, read_mem, write_mem};

// Free Fire India 1.135.1 (versionCode 2019121492) - libil2cpp.so RVAs and offsets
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
const PLAYER_AIM_ROTATION_OFF: u64 = 0x68c;
const PLAYER_HEAD_TF_OFF: u64 = 0x720;

// UnityEngine (libunity.so) native transform offsets
const UNITY_COMP_CACHED_PTR_OFF: u64 = 0x10;
const UNITY_COMP_GO_OFF: u64 = 0x30;
const UNITY_GO_COMPS_OFF: u64 = 0x30;
const UNITY_COMPS_TRANSFORM_OFF: u64 = 0x8;
const UNITY_TF_ACCESS_OFF: u64 = 0x38;
const UNITY_TF_INDEX_OFF: u64 = 0x40;
const UNITY_TA_MATRICES_OFF: u64 = 0x18;
const UNITY_TA_PARENTS_OFF: u64 = 0x20;
const UNITY_TMATRIX_STRIDE: u64 = 0x30;

const MAX_PLAYERS: usize = 128;
const MAX_TF_DEPTH: usize = 32;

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

fn read_quat(pid: i32, addr: u64) -> Result<[f32; 4], String> {
    let b = read_mem(pid, addr, 16)?;
    Ok([
        f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        f32::from_le_bytes([b[4], b[5], b[6], b[7]]),
        f32::from_le_bytes([b[8], b[9], b[10], b[11]]),
        f32::from_le_bytes([b[12], b[13], b[14], b[15]]),
    ])
}

fn write_quat(pid: i32, addr: u64, q: [f32; 4]) -> Result<(), String> {
    let mut buf = [0u8; 16];
    for (i, v) in q.iter().enumerate() {
        buf[i * 4..(i + 1) * 4].copy_from_slice(&v.to_le_bytes());
    }
    write_mem(pid, addr, &buf)?;
    Ok(())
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
    let mut up = [0.0f32, 1.0, 0.0];
    if f[1].abs() > 0.999 {
        up = [0.0, 0.0, 1.0];
    }

    // Unity left-handed: right = normalize(cross(up, forward)), up_ortho = cross(forward, right)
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

    // Rotation matrix columns: r, u, f
    let m00 = r[0];
    let m11 = u[1];
    let m22 = f[2];
    let trace = m00 + m11 + m22;
    let q = if trace > 0.0 {
        let s = (trace + 1.0).sqrt() * 2.0;
        [
            (u[2] - f[1]) / s,
            (f[0] - r[2]) / s,
            (r[1] - u[0]) / s,
            0.25 * s,
        ]
    } else if m00 > m11 && m00 > m22 {
        let s = (1.0 + m00 - m11 - m22).sqrt() * 2.0;
        [
            0.25 * s,
            (r[1] + u[0]) / s,
            (f[0] + r[2]) / s,
            (u[2] - f[1]) / s,
        ]
    } else if m11 > m22 {
        let s = (1.0 + m11 - m00 - m22).sqrt() * 2.0;
        [
            (r[1] + u[0]) / s,
            0.25 * s,
            (u[2] + f[1]) / s,
            (f[0] - r[2]) / s,
        ]
    } else {
        let s = (1.0 + m22 - m00 - m11).sqrt() * 2.0;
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
    let dot = (a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3]).abs().min(1.0);
    2.0 * dot.acos().to_degrees()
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

fn read_camera_pos(pid: i32, match_game: u64) -> Option<[f32; 3]> {
    let follow_cam = read_u64(pid, match_game + MATCH_GAME_FOLLOW_CAM_OFF).ok()?;
    if !is_valid_ptr(follow_cam) {
        return None;
    }
    let main_cam = read_u64(pid, follow_cam + FOLLOW_CAM_CAMERA_OFF).ok()?;
    if !is_valid_ptr(main_cam) {
        return None;
    }
    let native_cam = read_u64(pid, main_cam + UNITY_COMP_CACHED_PTR_OFF).ok()?;
    if !is_valid_ptr(native_cam) {
        return None;
    }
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

pub fn probe_match(pid: i32) -> Result<(), String> {
    let base = find_module_base(pid, "libil2cpp.so")?;
    let mg = resolve_match_game(pid, base).ok_or("MatchGame is null (not in match)")?;
    let m = read_u64(pid, mg + MATCH_GAME_MATCH_OFF)?;
    let lp = if is_valid_ptr(m) {
        read_u64(pid, m + MATCH_LOCAL_PLAYER_OFF).unwrap_or(0)
    } else {
        0
    };
    let dict = if is_valid_ptr(m) {
        read_u64(pid, m + MATCH_PLAYERS_DICT_OFF).unwrap_or(0)
    } else {
        0
    };
    let count = if is_valid_ptr(dict) {
        read_i32(pid, dict + DICT_COUNT_OFF).unwrap_or(-1)
    } else {
        -1
    };
    println!(
        "il2cpp=0x{:x} match_game=0x{:x} match=0x{:x} local_player=0x{:x} players_dict=0x{:x} count={}",
        base, mg, m, lp, dict, count
    );
    Ok(())
}

pub fn run_aimbot(pid: i32, smooth: f32, fov_deg: f32, max_dist: f32) -> Result<(), String> {
    let base = find_module_base(pid, "libil2cpp.so")?;
    println!(
        "aimbot attached pid={} il2cpp=0x{:x} smooth={:.2} fov={:.1} max_dist={:.1}",
        pid, base, smooth, fov_deg, max_dist
    );

    let max_dist_sq = max_dist * max_dist;
    loop {
        thread::sleep(Duration::from_millis(8));

        if read_u32(pid, base).is_err() {
            println!("target process {} exited", pid);
            return Ok(());
        }

        let Some(mg) = resolve_match_game(pid, base) else {
            thread::sleep(Duration::from_millis(100));
            continue;
        };
        let Ok(match_ptr) = read_u64(pid, mg + MATCH_GAME_MATCH_OFF) else {
            continue;
        };
        if !is_valid_ptr(match_ptr) {
            thread::sleep(Duration::from_millis(100));
            continue;
        }
        let Ok(local_player) = read_u64(pid, match_ptr + MATCH_LOCAL_PLAYER_OFF) else {
            continue;
        };
        if !is_valid_ptr(local_player) {
            continue;
        }
        if read_u8(pid, local_player + ATTACKABLE_IS_DEAD_OFF).unwrap_or(1) != 0 {
            continue;
        }
        let Ok(cur_rot) = read_quat(pid, local_player + PLAYER_AIM_ROTATION_OFF) else {
            continue;
        };
        if !is_valid_quat(cur_rot) {
            continue;
        }

        let origin = match read_camera_pos(pid, mg) {
            Some(p) => p,
            None => {
                let Ok(tf) = read_u64(pid, local_player + PLAYER_HEAD_TF_OFF) else {
                    continue;
                };
                match read_managed_transform_pos(pid, tf) {
                    Some(p) => p,
                    None => continue,
                }
            }
        };

        let Ok(dict) = read_u64(pid, match_ptr + MATCH_PLAYERS_DICT_OFF) else {
            continue;
        };
        if !is_valid_ptr(dict) {
            continue;
        }
        let Ok(entries_arr) = read_u64(pid, dict + DICT_ENTRIES_OFF) else {
            continue;
        };
        let Ok(count) = read_i32(pid, dict + DICT_COUNT_OFF) else {
            continue;
        };
        if !is_valid_ptr(entries_arr) || count <= 0 {
            continue;
        }
        let Ok(arr_len) = read_u32(pid, entries_arr + ARRAY_LEN_OFF) else {
            continue;
        };
        let n = (count as usize).min(arr_len as usize).min(MAX_PLAYERS);
        let Ok(raw_entries) = read_mem(pid, entries_arr + ARRAY_DATA_OFF, n * DICT_ENTRY_STRIDE) else {
            continue;
        };

        let mut best_rot: Option<[f32; 4]> = None;
        let mut best_score = f32::MAX;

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
            if read_u8(pid, player + ATTACKABLE_IS_DEAD_OFF).unwrap_or(1) != 0 {
                continue;
            }
            let Ok(head_tf) = read_u64(pid, player + PLAYER_HEAD_TF_OFF) else {
                continue;
            };
            let Some(head_pos) = read_managed_transform_pos(pid, head_tf) else {
                continue;
            };
            let dx = head_pos[0] - origin[0];
            let dy = head_pos[1] - origin[1];
            let dz = head_pos[2] - origin[2];
            let dist_sq = dx * dx + dy * dy + dz * dz;
            if dist_sq < 0.25 || dist_sq > max_dist_sq {
                continue;
            }
            let Some(req_rot) = look_rotation([dx, dy, dz]) else {
                continue;
            };
            let ang = quat_angle_deg(cur_rot, req_rot);
            if ang > fov_deg {
                continue;
            }
            if dist_sq < best_score {
                best_score = dist_sq;
                best_rot = Some(req_rot);
            }
        }

        if let Some(target_rot) = best_rot {
            let next_rot = quat_slerp(cur_rot, target_rot, smooth);
            let _ = write_quat(pid, local_player + PLAYER_AIM_ROTATION_OFF, next_rot);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{look_rotation, quat_angle_deg, quat_rotate_vec3, quat_slerp};

    #[test]
    fn identity_quat_preserves_vector() {
        let v = quat_rotate_vec3([0.0, 0.0, 0.0, 1.0], [1.0, 2.0, 3.0]);
        assert!((v[0] - 1.0).abs() < 1e-5);
        assert!((v[1] - 2.0).abs() < 1e-5);
        assert!((v[2] - 3.0).abs() < 1e-5);
    }

    #[test]
    fn look_rotation_forward_z_is_identity() {
        let q = look_rotation([0.0, 0.0, 1.0]).unwrap();
        assert!(quat_angle_deg(q, [0.0, 0.0, 0.0, 1.0]) < 1e-3);
    }

    #[test]
    fn look_rotation_rotates_z_to_target_dir() {
        let dir = [0.6f32, 0.2, 0.7745967];
        let q = look_rotation(dir).unwrap();
        let out = quat_rotate_vec3(q, [0.0, 0.0, 1.0]);
        assert!((out[0] - dir[0]).abs() < 1e-4);
        assert!((out[1] - dir[1]).abs() < 1e-4);
        assert!((out[2] - dir[2]).abs() < 1e-4);
    }

    #[test]
    fn slerp_midpoint_halves_angle() {
        let a = [0.0, 0.0, 0.0, 1.0];
        let b = look_rotation([1.0, 0.0, 0.0]).unwrap();
        let mid = quat_slerp(a, b, 0.5);
        let ang = quat_angle_deg(a, mid);
        assert!((ang - 45.0).abs() < 1e-2);
    }
}
