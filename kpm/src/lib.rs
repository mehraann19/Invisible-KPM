#![no_std]

use core::ffi::{c_char, c_int, c_void};
use core::panic::PanicInfo;
use core::sync::atomic::{AtomicBool, Ordering};

const NR_GETRESUID: c_int = 148;
const PROC_SUPER_MAGIC: u64 = 0x9fa0;

const IVX_MAGIC: u64 = 0x49565850;
const IVX_VERSION: u64 = 0x00010000;

const CMD_PROBE: u64 = 0;
const CMD_READ_MEM: u64 = 1;
const CMD_WRITE_MEM: u64 = 2;
const CMD_STATUS: u64 = 3;
const CMD_HWBP_CAPS: u64 = 4;
const CMD_HWBP_ADD: u64 = 5;
const CMD_HWBP_CLEAR: u64 = 6;
const CMD_HWBP_STAT: u64 = 7;

const MAX_HWBP: usize = 8;
const PERF_TYPE_BREAKPOINT: u32 = 5;
const HW_BREAKPOINT_X: u32 = 4;
const HW_BREAKPOINT_LEN_4: u64 = 4;
const MODE_RET_VOID: u32 = 0;
const MODE_RET_F32: u32 = 1;
const MODE_RET_U64: u32 = 2;
const MODE_ADD_S1_MOV_X0_X19: u32 = 3;
const TASK_FPSIMD_OFF: usize = 3600;

static HOOK_ACTIVE: AtomicBool = AtomicBool::new(true);
static FSNOTIFY_ACTIVE: AtomicBool = AtomicBool::new(true);

#[repr(C)]
pub struct HookFargs {
    pub chain: *mut c_void,
    pub skip_origin: u32,
    pub _pad0: u32,
    pub local: [u64; 8],
    pub ret: u64,
    pub args: [u64; 12],
}

#[repr(C)]
pub struct SyscallRegs {
    pub regs: [u64; 31],
    pub sp: u64,
    pub pc: u64,
    pub pstate: u64,
}

#[repr(C)]
pub struct MemRequest {
    pub pid: i32,
    pub flags: u32,
    pub addr: u64,
    pub buf: u64,
    pub len: u64,
}

#[repr(C)]
pub struct HwbpRequest {
    pub tid: i32,
    pub mode: u32,
    pub addr: u64,
    pub val_bits: u64,
}

#[repr(C)]
struct PtRegs {
    regs: [u64; 31],
    sp: u64,
    pc: u64,
    pstate: u64,
}

#[repr(C)]
struct UserFpsimdState {
    vregs: [u128; 32],
    fpsr: u32,
    fpcr: u32,
    _pad: [u32; 2],
}

#[repr(C)]
struct PerfEventAttr {
    type_: u32,
    size: u32,
    config: u64,
    sample_period: u64,
    sample_type: u64,
    read_format: u64,
    flags: u64,
    wakeup_events: u32,
    bp_type: u32,
    bp_addr: u64,
    bp_len: u64,
    _rest: [u8; 64],
}

const _: () = assert!(core::mem::size_of::<UserFpsimdState>() == 528);
const _: () = assert!(core::mem::size_of::<PerfEventAttr>() == 136);

#[derive(Copy, Clone)]
struct HwbpSlot {
    active: bool,
    tid: i32,
    mode: u32,
    addr: u64,
    val_bits: u64,
    hits: u64,
    ev: *mut c_void,
}

impl HwbpSlot {
    const fn empty() -> Self {
        Self {
            active: false,
            tid: 0,
            mode: 0,
            addr: 0,
            val_bits: 0,
            hits: 0,
            ev: core::ptr::null_mut(),
        }
    }
}

static mut HWBP_SLOTS: [HwbpSlot; MAX_HWBP] = [HwbpSlot::empty(); MAX_HWBP];

#[allow(dead_code)]
extern "C" {
    static kver: u32;
    static kallsyms_lookup_name: unsafe extern "C" fn(*const c_char) -> u64;
    fn current_uid() -> u32;
    fn hook_wrap(func: *mut c_void, narg: c_int, before: *const c_void, after: *const c_void, udata: *mut c_void) -> c_int;
    fn hook_unwrap_remove(func: *mut c_void, before: *const c_void, after: *const c_void, remove: c_int);
    #[cfg(feature = "kp013")]
    fn hook_syscalln_override(nr: c_int, narg: c_int, before: *const c_void, after: *const c_void, udata: *mut c_void) -> c_int;
    #[cfg(feature = "kp013")]
    fn unhook_syscalln(nr: c_int, before: *const c_void, after: *const c_void);
    #[cfg(feature = "kp014")]
    fn hook_syscalln_gated(nr: c_int, narg: c_int, before: *const c_void, after: *const c_void, udata: *mut c_void) -> c_int;
    #[cfg(feature = "kp014")]
    fn unhook_syscalln_gated(nr: c_int, before: *const c_void, after: *const c_void);
}

#[link_section = ".kpm.info"]
#[no_mangle]
#[used]
static KPM_INFO: [u8; 110] = *b"name=INVISIBLEX\0version=1.0.0\0license=GPL V2\0author=sheikhmehraann\0description=InvisibleX Rust Memory Engine\0\0";

#[link_section = ".kpm.init"]
#[no_mangle]
#[used]
static KPM_INIT: extern "C" fn(*const c_char, *const c_char) -> c_int = kpm_init;

#[link_section = ".kpm.exit"]
#[no_mangle]
#[used]
static KPM_EXIT: extern "C" fn(*mut c_void) -> c_int = kpm_exit;

#[link_section = ".kpm.ctl0"]
#[no_mangle]
#[used]
static KPM_CTL0: extern "C" fn(*const c_char, *mut c_char, c_int) -> c_int = kpm_ctl0;

type FindTaskByVpidFn = unsafe extern "C" fn(i32) -> *mut c_void;
type GetTaskMmFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type MmputFn = unsafe extern "C" fn(*mut c_void);
type AccessProcessVmFn = unsafe extern "C" fn(*mut c_void, u64, *mut c_void, c_int, u32) -> c_int;
type CopyFromUserFn = unsafe extern "C" fn(*mut c_void, *const c_void, usize) -> usize;
type CopyToUserFn = unsafe extern "C" fn(*mut c_void, *const c_void, usize) -> usize;
type VmallocFn = unsafe extern "C" fn(usize) -> *mut c_void;
type VfreeFn = unsafe extern "C" fn(*const c_void);
type CopyKernelNofaultFn = unsafe extern "C" fn(*mut c_void, *const c_void, usize) -> c_int;
type HwBreakpointSlotsFn = unsafe extern "C" fn(c_int) -> c_int;
type RegisterUserHwbpFn = unsafe extern "C" fn(*mut PerfEventAttr, *const c_void, *mut c_void, *mut c_void) -> *mut c_void;
type UnregisterHwbpFn = unsafe extern "C" fn(*mut c_void);
type FpsimdSaveFn = unsafe extern "C" fn(*mut UserFpsimdState);
type FpsimdUpdateFn = unsafe extern "C" fn(*const UserFpsimdState);
type FindGetPidFn = unsafe extern "C" fn(i32) -> *mut c_void;
type GetPidTaskFn = unsafe extern "C" fn(*mut c_void, c_int) -> *mut c_void;
type PutPidFn = unsafe extern "C" fn(*mut c_void);

static mut FN_FIND_TASK: Option<FindTaskByVpidFn> = None;
static mut FN_GET_TASK_MM: Option<GetTaskMmFn> = None;
static mut FN_MMPUT: Option<MmputFn> = None;
static mut FN_ACCESS_VM: Option<AccessProcessVmFn> = None;
static mut FN_COPY_FROM_USER: Option<CopyFromUserFn> = None;
static mut FN_COPY_TO_USER: Option<CopyToUserFn> = None;
static mut FN_VMALLOC: Option<VmallocFn> = None;
static mut FN_VFREE: Option<VfreeFn> = None;
static mut FN_COPY_KERNEL_NOFAULT: Option<CopyKernelNofaultFn> = None;
static mut FN_HWBP_SLOTS: Option<HwBreakpointSlotsFn> = None;
static mut FN_REG_HWBP: Option<RegisterUserHwbpFn> = None;
static mut FN_UNREG_HWBP: Option<UnregisterHwbpFn> = None;
static mut FN_FPSIMD_SAVE: Option<FpsimdSaveFn> = None;
static mut FN_FPSIMD_UPDATE: Option<FpsimdUpdateFn> = None;
static mut FN_FIND_GET_PID: Option<FindGetPidFn> = None;
static mut FN_GET_PID_TASK: Option<GetPidTaskFn> = None;
static mut FN_PUT_PID: Option<PutPidFn> = None;
static mut FSNOTIFY_ADDR: *mut c_void = core::ptr::null_mut();

unsafe fn lookup(name: &[u8]) -> u64 {
    kallsyms_lookup_name(name.as_ptr() as *const c_char)
}

unsafe fn resolve_symbols() -> bool {
    let find_task = lookup(b"find_task_by_vpid\0");
    let get_mm = lookup(b"get_task_mm\0");
    let mmput = lookup(b"mmput\0");
    let access_vm = lookup(b"access_process_vm\0");
    let mut cfu = lookup(b"__arch_copy_from_user\0");
    if cfu == 0 {
        cfu = lookup(b"_copy_from_user\0");
    }
    let mut ctu = lookup(b"__arch_copy_to_user\0");
    if ctu == 0 {
        ctu = lookup(b"_copy_to_user\0");
    }
    let mut vm = lookup(b"vmalloc\0");
    if vm == 0 {
        vm = lookup(b"vmalloc_noprof\0");
    }
    let vf = lookup(b"vfree\0");

    if find_task == 0 || access_vm == 0 || cfu == 0 || ctu == 0 || vm == 0 || vf == 0 {
        return false;
    }

    FN_FIND_TASK = Some(core::mem::transmute(find_task));
    if get_mm != 0 {
        FN_GET_TASK_MM = Some(core::mem::transmute(get_mm));
    }
    if mmput != 0 {
        FN_MMPUT = Some(core::mem::transmute(mmput));
    }
    FN_ACCESS_VM = Some(core::mem::transmute(access_vm));
    FN_COPY_FROM_USER = Some(core::mem::transmute(cfu));
    FN_COPY_TO_USER = Some(core::mem::transmute(ctu));
    FN_VMALLOC = Some(core::mem::transmute(vm));
    FN_VFREE = Some(core::mem::transmute(vf));
    let mut ckn = lookup(b"copy_from_kernel_nofault\0");
    if ckn == 0 {
        ckn = lookup(b"probe_kernel_read\0");
    }
    if ckn != 0 {
        FN_COPY_KERNEL_NOFAULT = Some(core::mem::transmute(ckn));
    }

    let hslots = lookup(b"hw_breakpoint_slots\0");
    let hreg = lookup(b"register_user_hw_breakpoint\0");
    let hunreg = lookup(b"unregister_hw_breakpoint\0");
    let fsave = lookup(b"fpsimd_save_state\0");
    let fupd = lookup(b"fpsimd_update_current_state\0");
    let fgpid = lookup(b"find_get_pid\0");
    let gptask = lookup(b"get_pid_task\0");
    let ppid = lookup(b"put_pid\0");

    if hslots != 0 {
        FN_HWBP_SLOTS = Some(core::mem::transmute(hslots));
    }
    if hreg != 0 {
        FN_REG_HWBP = Some(core::mem::transmute(hreg));
    }
    if hunreg != 0 {
        FN_UNREG_HWBP = Some(core::mem::transmute(hunreg));
    }
    if fsave != 0 {
        FN_FPSIMD_SAVE = Some(core::mem::transmute(fsave));
    }
    if fupd != 0 {
        FN_FPSIMD_UPDATE = Some(core::mem::transmute(fupd));
    }
    if fgpid != 0 {
        FN_FIND_GET_PID = Some(core::mem::transmute(fgpid));
    }
    if gptask != 0 {
        FN_GET_PID_TASK = Some(core::mem::transmute(gptask));
    }
    if ppid != 0 {
        FN_PUT_PID = Some(core::mem::transmute(ppid));
    }

    FSNOTIFY_ADDR = lookup(b"fsnotify\0") as *mut c_void;
    true
}

unsafe extern "C" fn before_getresuid(fargs: *mut HookFargs, _udata: *mut c_void) {
    if !HOOK_ACTIVE.load(Ordering::Relaxed) || fargs.is_null() {
        return;
    }
    if current_uid() != 0 {
        return;
    }

    let regs = (*fargs).args[0] as *mut u64;
    if regs.is_null() {
        return;
    }

    let magic = *regs.add(0);
    if magic != IVX_MAGIC {
        return;
    }

    let cmd = *regs.add(1);
    let arg = *regs.add(2);

    (*fargs).skip_origin = 1;

    let reply: u64 = match cmd {
        CMD_PROBE => IVX_VERSION,
        CMD_STATUS => ((kver as u64) << 8) | (FSNOTIFY_ACTIVE.load(Ordering::Relaxed) as u64),
        CMD_READ_MEM | CMD_WRITE_MEM => {
            let mut req = MemRequest {
                pid: 0,
                flags: 0,
                addr: 0,
                buf: 0,
                len: 0,
            };
            let rc: i64 = if let Some(cfu) = FN_COPY_FROM_USER {
                if cfu(
                    &mut req as *mut MemRequest as *mut c_void,
                    arg as *const c_void,
                    core::mem::size_of::<MemRequest>(),
                ) != 0
                {
                    -14
                } else if req.len == 0 || req.len > (4 * 1024 * 1024) {
                    -22
                } else if let (Some(find_task), Some(vmalloc), Some(vfree), Some(access_vm), Some(ctu)) =
                    (FN_FIND_TASK, FN_VMALLOC, FN_VFREE, FN_ACCESS_VM, FN_COPY_TO_USER)
                {
                    let task = find_task(req.pid);
                    if task.is_null() {
                        -3
                    } else {
                        let kbuf = vmalloc(req.len as usize);
                        if kbuf.is_null() {
                            -12
                        } else {
                            let n = if cmd == CMD_READ_MEM {
                                let r = access_vm(task, req.addr, kbuf, req.len as c_int, 0);
                                if r > 0 && ctu(req.buf as *mut c_void, kbuf, r as usize) == 0 {
                                    r as i64
                                } else {
                                    -14
                                }
                            } else if cfu(kbuf, req.buf as *const c_void, req.len as usize) == 0 {
                                let mut r = access_vm(task, req.addr, kbuf, req.len as c_int, 0x09);
                                if r <= 0 {
                                    r = access_vm(task, req.addr, kbuf, req.len as c_int, 0x11);
                                }
                                if r <= 0 {
                                    r = access_vm(task, req.addr, kbuf, req.len as c_int, 1);
                                }
                                if r > 0 { r as i64 } else { -102 }
                            } else {
                                -101
                            };
                            vfree(kbuf);
                            n
                        }
                    }
                } else {
                    -38
                }
            } else {
                -38
            };
            rc as u64
        }
        CMD_HWBP_CAPS => {
            if let Some(slots_fn) = FN_HWBP_SLOTS {
                (slots_fn(0) as i64) as u64
            } else {
                (-38i64) as u64
            }
        }
        CMD_HWBP_ADD => hwbp_add(arg) as u64,
        CMD_HWBP_CLEAR => {
            hwbp_clear_all();
            0
        }
        CMD_HWBP_STAT => hwbp_total_hits(),
        _ => (-22i64) as u64,
    };

    *regs.add(0) = reply;
    (*fargs).ret = reply;
}

fn f32_add_soft(a: u32, b: u32) -> u32 {
    if (a & 0x7fff_ffff) == 0 {
        return b;
    }
    if (b & 0x7fff_ffff) == 0 {
        return a;
    }
    let mut sa = (a >> 31) & 1;
    let mut sb = (b >> 31) & 1;
    let mut ea = ((a >> 23) & 0xff) as i32;
    let mut eb = ((b >> 23) & 0xff) as i32;
    if ea == 0xff || eb == 0xff {
        return a;
    }
    let mut ma = if ea != 0 { 0x80_0000 | (a & 0x7f_ffff) } else { (a & 0x7f_ffff) << 1 } << 3;
    let mut mb = if eb != 0 { 0x80_0000 | (b & 0x7f_ffff) } else { (b & 0x7f_ffff) << 1 } << 3;
    if ea == 0 {
        ea = 1;
    }
    if eb == 0 {
        eb = 1;
    }
    if ea < eb || (ea == eb && ma < mb) {
        core::mem::swap(&mut ea, &mut eb);
        core::mem::swap(&mut ma, &mut mb);
        core::mem::swap(&mut sa, &mut sb);
    }
    let shift = (ea - eb) as u32;
    if shift > 27 {
        return (sa << 31) | (((ea as u32) & 0xff) << 23) | ((ma >> 3) & 0x7f_ffff);
    }
    let mb_aligned = mb >> shift;
    let mut m = if sa == sb {
        let sum = ma + mb_aligned;
        if sum >= (1 << 27) {
            ea += 1;
            sum >> 1
        } else {
            sum
        }
    } else {
        let mut diff = ma - mb_aligned;
        if diff == 0 {
            return 0;
        }
        while diff < (1 << 26) && ea > 1 {
            diff <<= 1;
            ea -= 1;
        }
        diff
    };
    if ea >= 0xff {
        return (sa << 31) | 0x7f80_0000;
    }
    if (m & 4) != 0 && ((m & 3) != 0 || (m & 8) != 0) {
        m += 8;
        if m >= (1 << 27) {
            m >>= 1;
            ea += 1;
        }
    }
    (sa << 31) | (((ea as u32) & 0xff) << 23) | ((m >> 3) & 0x7f_ffff)
}

unsafe extern "C" fn hwbp_handler(bp: *mut c_void, _data: *mut c_void, regs_raw: *mut c_void) {
    if bp.is_null() || regs_raw.is_null() {
        return;
    }
    let regs = regs_raw as *mut PtRegs;
    for slot in HWBP_SLOTS.iter_mut() {
        if slot.active && slot.ev == bp {
            slot.hits = slot.hits.wrapping_add(1);
            match slot.mode {
                MODE_RET_F32 => {
                    let cpacr: u64;
                    core::arch::asm!("mrs {}, cpacr_el1", out(reg) cpacr, options(nomem, nostack));
                    let fpen = (cpacr >> 20) & 3;
                    if fpen == 3 {
                        if let (Some(save), Some(update)) = (FN_FPSIMD_SAVE, FN_FPSIMD_UPDATE) {
                            let mut fs = UserFpsimdState {
                                vregs: [0; 32],
                                fpsr: 0,
                                fpcr: 0,
                                _pad: [0; 2],
                            };
                            save(&mut fs);
                            fs.vregs[0] = (slot.val_bits as u32) as u128;
                            update(&fs);
                        }
                    } else {
                        let cur: u64;
                        core::arch::asm!("mrs {}, sp_el0", out(reg) cur, options(nomem, nostack));
                        if cur >= 0xffff_0000_0000_0000 {
                            let v0_ptr = (cur as *mut u8).add(TASK_FPSIMD_OFF) as *mut u128;
                            *v0_ptr = (slot.val_bits as u32) as u128;
                        }
                    }
                }
                MODE_RET_U64 => {
                    (*regs).regs[0] = slot.val_bits;
                }
                MODE_ADD_S1_MOV_X0_X19 => {
                    let delta = slot.val_bits as u32;
                    let cpacr: u64;
                    core::arch::asm!("mrs {}, cpacr_el1", out(reg) cpacr, options(nomem, nostack));
                    let fpen = (cpacr >> 20) & 3;
                    if fpen == 3 {
                        if let (Some(save), Some(update)) = (FN_FPSIMD_SAVE, FN_FPSIMD_UPDATE) {
                            let mut fs = UserFpsimdState {
                                vregs: [0; 32],
                                fpsr: 0,
                                fpcr: 0,
                                _pad: [0; 2],
                            };
                            save(&mut fs);
                            let cur_s1 = fs.vregs[1] as u32;
                            let new_s1 = f32_add_soft(cur_s1, delta);
                            fs.vregs[1] = (fs.vregs[1] & !0xffff_ffffu128) | (new_s1 as u128);
                            update(&fs);
                        }
                    } else {
                        let cur: u64;
                        core::arch::asm!("mrs {}, sp_el0", out(reg) cur, options(nomem, nostack));
                        if cur >= 0xffff_0000_0000_0000 {
                            let v1_ptr = ((cur as *mut u8).add(TASK_FPSIMD_OFF) as *mut u128).add(1);
                            let cur_v1 = *v1_ptr;
                            let new_s1 = f32_add_soft(cur_v1 as u32, delta);
                            *v1_ptr = (cur_v1 & !0xffff_ffffu128) | (new_s1 as u128);
                        }
                    }
                    (*regs).regs[0] = (*regs).regs[19];
                    (*regs).pc = (*regs).pc.wrapping_add(4);
                    return;
                }
                _ => {}
            }
            (*regs).pc = (*regs).regs[30];
            return;
        }
    }
}

unsafe fn is_err_or_null(p: *mut c_void) -> bool {
    if p.is_null() {
        return true;
    }
    let v = p as isize;
    v < 0 && v >= -4095
}

unsafe fn hwbp_add(user_arg: u64) -> i64 {
    let (Some(cfu), Some(reg), Some(fgpid), Some(gptask), Some(ppid)) = (
        FN_COPY_FROM_USER,
        FN_REG_HWBP,
        FN_FIND_GET_PID,
        FN_GET_PID_TASK,
        FN_PUT_PID,
    ) else {
        return -38;
    };

    let mut req = HwbpRequest {
        tid: 0,
        mode: 0,
        addr: 0,
        val_bits: 0,
    };
    if cfu(
        &mut req as *mut HwbpRequest as *mut c_void,
        user_arg as *const c_void,
        core::mem::size_of::<HwbpRequest>(),
    ) != 0
    {
        return -14;
    }
    if req.tid <= 0 || req.addr == 0 || req.mode > MODE_ADD_S1_MOV_X0_X19 {
        return -22;
    }

    let mut free_idx: Option<usize> = None;
    for (i, slot) in HWBP_SLOTS.iter().enumerate() {
        if !slot.active {
            free_idx = Some(i);
            break;
        }
    }
    let Some(idx) = free_idx else {
        return -28;
    };

    let pid_s = fgpid(req.tid);
    if pid_s.is_null() {
        return -3;
    }
    let task = gptask(pid_s, 0);
    ppid(pid_s);
    if task.is_null() {
        return -3;
    }

    let mut attr = PerfEventAttr {
        type_: PERF_TYPE_BREAKPOINT,
        size: core::mem::size_of::<PerfEventAttr>() as u32,
        config: 0,
        sample_period: 1,
        sample_type: 0,
        read_format: 0,
        flags: (1 << 5) | (1 << 6),
        wakeup_events: 0,
        bp_type: HW_BREAKPOINT_X,
        bp_addr: req.addr,
        bp_len: HW_BREAKPOINT_LEN_4,
        _rest: [0; 64],
    };

    let ev = reg(
        &mut attr,
        hwbp_handler as *const c_void,
        &mut HWBP_SLOTS[idx] as *mut HwbpSlot as *mut c_void,
        task,
    );
    if is_err_or_null(ev) {
        let err = ev as isize;
        return if err < 0 && err >= -4095 { err as i64 } else { -12 };
    }

    HWBP_SLOTS[idx] = HwbpSlot {
        active: true,
        tid: req.tid,
        mode: req.mode,
        addr: req.addr,
        val_bits: req.val_bits,
        hits: 0,
        ev,
    };
    idx as i64
}

unsafe fn hwbp_clear_all() {
    let Some(unreg) = FN_UNREG_HWBP else {
        return;
    };
    for slot in HWBP_SLOTS.iter_mut() {
        if slot.active && !slot.ev.is_null() {
            slot.active = false;
            let ev = slot.ev;
            slot.ev = core::ptr::null_mut();
            unreg(ev);
        }
    }
}

unsafe fn hwbp_total_hits() -> u64 {
    let mut total = 0u64;
    for slot in HWBP_SLOTS.iter() {
        if slot.active {
            total = total.wrapping_add(slot.hits);
        }
    }
    total
}

unsafe fn read_kernel_u64(ptr: u64) -> Option<u64> {
    if ptr < 0xffff_0000_0000_0000 || (ptr & 7) != 0 {
        return None;
    }
    let ckn = FN_COPY_KERNEL_NOFAULT?;
    let mut val: u64 = 0;
    if ckn(&mut val as *mut u64 as *mut c_void, ptr as *const c_void, 8) == 0 {
        Some(val)
    } else {
        None
    }
}

unsafe fn is_proc_inode(inode_ptr: u64) -> bool {
    let Some(sb) = read_kernel_u64(inode_ptr.wrapping_add(40)) else {
        return false;
    };
    let Some(magic) = read_kernel_u64(sb.wrapping_add(96)) else {
        return false;
    };
    magic == PROC_SUPER_MAGIC
}

unsafe extern "C" fn before_fsnotify(fargs: *mut HookFargs, _udata: *mut c_void) {
    if !FSNOTIFY_ACTIVE.load(Ordering::Relaxed) || fargs.is_null() {
        return;
    }
    let dir = (*fargs).args[3];
    let inode = (*fargs).args[5];
    if (dir != 0 && is_proc_inode(dir)) || (inode != 0 && is_proc_inode(inode)) {
        (*fargs).skip_origin = 1;
        (*fargs).ret = 0;
    }
}

#[no_mangle]
pub extern "C" fn kpm_init(args: *const c_char, _reserved: *const c_char) -> c_int {
    unsafe {
        if !resolve_symbols() {
            return -2;
        }

        #[cfg(feature = "kp013")]
        let rc = hook_syscalln_override(
            NR_GETRESUID,
            3,
            before_getresuid as *const c_void,
            core::ptr::null(),
            core::ptr::null_mut(),
        );
        #[cfg(feature = "kp014")]
        let rc = hook_syscalln_gated(
            NR_GETRESUID,
            3,
            before_getresuid as *const c_void,
            core::ptr::null(),
            core::ptr::null_mut(),
        );

        if rc != 0 {
            return rc;
        }

        if !FSNOTIFY_ADDR.is_null() {
            let _ = hook_wrap(
                FSNOTIFY_ADDR,
                7,
                before_fsnotify as *const c_void,
                core::ptr::null(),
                core::ptr::null_mut(),
            );
        }

        if !args.is_null() && *args == b'o' as c_char && *args.add(1) == b'n' as c_char {
            HOOK_ACTIVE.store(true, Ordering::Relaxed);
        }

        0
    }
}

#[no_mangle]
pub extern "C" fn kpm_exit(_reserved: *mut c_void) -> c_int {
    unsafe {
        HOOK_ACTIVE.store(false, Ordering::Relaxed);
        hwbp_clear_all();
        #[cfg(feature = "kp013")]
        unhook_syscalln(NR_GETRESUID, before_getresuid as *const c_void, core::ptr::null());
        #[cfg(feature = "kp014")]
        unhook_syscalln_gated(NR_GETRESUID, before_getresuid as *const c_void, core::ptr::null());

        if !FSNOTIFY_ADDR.is_null() {
            hook_unwrap_remove(
                FSNOTIFY_ADDR,
                before_fsnotify as *const c_void,
                core::ptr::null(),
                1,
            );
        }
        0
    }
}

#[no_mangle]
pub extern "C" fn kpm_ctl0(ctl_args: *const c_char, out_msg: *mut c_char, outlen: c_int) -> c_int {
    if ctl_args.is_null() {
        return -22;
    }
    unsafe {
        let len = (0..64).take_while(|&i| *ctl_args.add(i) != 0).count();
        let slice = core::slice::from_raw_parts(ctl_args as *const u8, len);
        let msg: &[u8] = match slice {
            b"on" => {
                HOOK_ACTIVE.store(true, Ordering::Relaxed);
                b"active\0"
            }
            b"off" => {
                HOOK_ACTIVE.store(false, Ordering::Relaxed);
                b"inactive\0"
            }
            b"status" | b"info" => {
                if HOOK_ACTIVE.load(Ordering::Relaxed) {
                    b"active\0"
                } else {
                    b"inactive\0"
                }
            }
            _ => b"unknown\0",
        };
        if !out_msg.is_null() && outlen > 0 {
            if let Some(ctu) = FN_COPY_TO_USER {
                let n = core::cmp::min(msg.len(), (outlen as usize).saturating_sub(1));
                let _ = ctu(out_msg as *mut c_void, msg.as_ptr() as *const c_void, n);
                let nul: u8 = 0;
                let _ = ctu(out_msg.add(n) as *mut c_void, &nul as *const u8 as *const c_void, 1);
            }
        }
        0
    }
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {}
}
