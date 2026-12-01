//! `nn_boss`: SpotPass tasks and their storage, as Cemu's `nn_boss.cpp` over its IOSU `boss`
//! service (`boss_service.cpp`) with online play off.
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                            ▲▲▲▲▲▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ "download news     │   │ nn/boss.rs               │   │ tasks that end in  │
//! │ in the background" │──►│ ──────────────────────── │──►│ an error, local    │
//! │                    │   │ SpotPass                 │   │ storage files      │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! The library builds C++ objects in guest memory (tasks, task settings, storages, data files)
//! with vtables whose destructors are the exported `__dt__` functions. Requests Cemu sends to
//! `/dev/boss` are answered here directly:
//!
//! - Registered tasks are kept by task ID. A task that runs is picked up by the daemon, which
//!   Cemu looks at every 100 ms; with no network it ends at once with `DoneError`.
//! - Storages and data files are what earlier downloads left under
//!   `/vol/storage_mlc01/usr/boss/<title>/user/common/`: a `fad.db` list per storage, and the
//!   files under `data/<storage>/<file id>`.
//!
//! Terms such as HLE, JIT or shader are explained in `docs/guide/wiiu_term.md`.
use std::collections::BTreeMap;

use wiiu_hle_macros::hle_export;
use wiiu_memory::Memory;

use crate::{
    coreinit::{fs::mutate::PERSISTENT_ID, mem::exp_api},
    hle::{HleContext, HleError, HleExport},
    process::INTERNAL_LIBRARY,
};

/// `nn::Result`s of module BOSS (`BUILD_NN_RESULT`, module 2), as Cemu writes them.
const SUCCESS: u32 = 0x0020_0080;
const INVALID_PARAM: u32 = 0xC020_3780;
const DATA_LIST_FAILED: u32 = 0xA022_0300;
const CERTIFICATES_FULL: u32 = 0xA022_0D00;
const STORAGE_NOT_EXIST: u32 = 0xA025_AA00;
const FAD_ENTRY_NOT_EXIST: u32 = 0xA021_FB00;
const PLACEHOLDER_ERROR: u32 = 0x8000_0000;

/// What `GetBossState` answers (a stub in Cemu too).
const BOSS_STATE: u32 = 7;
/// Header in front of objects the library allocates itself (`boss_new`).
const BOSS_MEM_MAGIC: u32 = 0xCAFE_4321;
/// The daemon looks for tasks to run this often (Cemu sleeps 100 ms between looks).
const DAEMON_PERIOD_TICKS: u64 = wiiu_peripherals::timebase::FREQUENCY / 10;

/// `CafeString` sizes.
const TASK_ID_SIZE: u32 = 8;
const DIRECTORY_NAME_SIZE: u32 = 8;
const DATA_NAME_SIZE: u32 = 0x20;
const URL_SIZE: u32 = 0x100;
const FILE_NAME_SIZE: u32 = 0x20;
const BOSS_CODE_SIZE: u32 = 0x20;
const SERVICE_TOKEN_SIZE: u32 = 0x200;

/// `nn::boss::TaskSetting` (`TaskSettingCore`, then padding up to the vtable pointer).
mod setting {
    pub const CORE_SIZE: u32 = 0xC00;
    pub const CLEARED: u32 = 0x1000;
    pub const PERSISTENT_ID: u32 = 0x00;
    pub const UKN08: u32 = 0x08;
    pub const UKN0C: u32 = 0x0C;
    pub const TASK_TYPE: u32 = 0x28;
    pub const PRIORITY: u32 = 0x2A;
    pub const MODE: u32 = 0x2B;
    pub const PERMISSION: u32 = 0x2C;
    pub const INTERVAL_B: u32 = 0x30;
    pub const LIFE_TIME_HIGH: u32 = 0x38;
    pub const LIFE_TIME_LOW: u32 = 0x3C;
    pub const INTERNAL_CLIENT_CERT: u32 = 0x41;
    pub const URL: u32 = 0x48;
    pub const INTERNAL_CA_CERT: u32 = 0x188;
    pub const HTTP_TIMEOUT: u32 = 0x18C;
    pub const SERVICE_TOKEN: u32 = 0x590;
    /// `rawUl.optionValue`.
    pub const RAW_UL_OPTION: u32 = 0x7C0;
    pub const RAW_DL_NEW_ARRIVAL: u32 = 0x7C0;
    pub const RAW_DL_LED: u32 = 0x7C1;
    pub const RAW_DL_DIRECTORY: u32 = 0x7C8;
    pub const RAW_DL_FILE_NAME: u32 = 0x7D0;
    pub const NBDL_BOSS_CODE: u32 = 0x7C0;
    pub const NBDL_DIRECTORY: u32 = 0x7E0;
    pub const NBDL_LIMIT_HIGH: u32 = 0x7F0;
    pub const NBDL_LIMIT_LOW: u32 = 0x7F4;
    pub const NBDL_FILE_NAME: u32 = 0x7F8;
    pub const VTABLE: u32 = 0x1000;
    pub const SIZE: u32 = 0x1004;
    /// `RawUlTaskSetting`.
    pub const RAW_UL_UKN: u32 = 0x1004;
    pub const RAW_UL_SPACE: u32 = 0x1010;
    /// `PlayReportSetting`.
    pub const REPORT_BUFFER: u32 = 0x1210;
    pub const REPORT_SIZE: u32 = 0x1214;
    pub const REPORT_UKN: u32 = 0x1218;
    pub const PLAY_REPORT_SIZE: u32 = 0x1220;
}

/// `TaskType` values.
const TASK_TYPE_NBDL: u16 = 2;
const TASK_TYPE_RAW_DL_1: u16 = 1;
const TASK_TYPE_RAW_DL_3: u16 = 3;
const TASK_TYPE_RAW_DL_9: u16 = 9;
const TASK_TYPE_PLAY_LOG_UPLOAD: u16 = 5;
const TASK_TYPE_PLAY_REPORT: u16 = 6;

/// `nn::boss::Task`: persistent ID, task ID, title ID, vtable.
mod task {
    pub const PERSISTENT_ID: u32 = 0x00;
    pub const TASK_ID: u32 = 0x08;
    pub const TITLE_ID: u32 = 0x10;
    pub const VTABLE: u32 = 0x18;
    pub const SIZE: u32 = 0x20;
}

/// `nn::boss::Storage`.
mod storage {
    pub const PERSISTENT_ID: u32 = 0x00;
    pub const KIND: u32 = 0x04;
    pub const NAME: u32 = 0x0B;
    pub const TITLE_ID: u32 = 0x18;
    pub const VTABLE: u32 = 0x20;
    pub const SIZE: u32 = 0x28;
}

/// `nn::boss::NsData`: its name, a copy of its storage, the read position.
mod ns_data {
    pub const NAME: u32 = 0x00;
    pub const STORAGE: u32 = 0x20;
    pub const SEEK: u32 = 0x48;
    pub const VTABLE: u32 = 0x50;
    pub const SIZE: u32 = 0x58;
}

/// `StorageKind` of raw downloads (the other one, 0, is NBDL).
const STORAGE_RAW_DL: u32 = 1;
const STORAGE_NBDL: u32 = 0;

/// `TaskState` of a registered task.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
enum TaskState {
    #[default]
    Initial,
    Stopped,
    Ready,
    Running,
    Done,
}

/// `TaskTurnState`, as the guest reads it.
mod turn {
    pub const UNKNOWN: u32 = 0;
    pub const READY: u32 = 4;
    pub const DONE_ERROR: u32 = 17;
}

/// A task registered with the daemon (Cemu's `RegisteredTask`).
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Default)]
struct RegisteredTask {
    /// The `TaskSettingCore` the title registered.
    settings: Vec<u8>,
    state: TaskState,
    turn_state: u32,
    /// When the task became ready to run (guest ticks).
    ready_at: u64,
    http_status: i32,
    content_length: u32,
}

/// Guest vtables of the library's classes.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, Default)]
struct VTables {
    title: u32,
    account: u32,
    task: u32,
    privileged_task: u32,
    almighty_task: u32,
    task_setting: u32,
    net_task_setting: u32,
    nbdl_task_setting: u32,
    raw_ul_task_setting: u32,
    raw_dl_task_setting: u32,
    play_report_setting: u32,
    storage: u32,
    almighty_storage: u32,
    ns_data: u32,
}

/// What Cemu's `nn_boss` and IOSU `boss` keep.
#[derive(serde::Serialize, serde::Deserialize, Debug, Default)]
pub struct BossState {
    init_counter: i32,
    initialized: bool,
    /// By task ID (Cemu's daemon ignores the persistent ID in the key too).
    tasks: BTreeMap<Vec<u8>, RegisteredTask>,
    vtables: Option<VTables>,
}

/// The vtables, made on first use: `rtti`, `dtor`, then per class entries of 8 bytes (two
/// offsets, then the function), each pointing at the class's destructor export.
fn vtables(ctx: &mut HleContext<'_>) -> Result<VTables, HleError> {
    if let Some(vtables) = ctx.os.boss.vtables {
        return Ok(vtables);
    }
    let mut make = |entries: u32, dtor: (&str, &str)| -> Result<u32, HleError> {
        let table = ctx.os.registry.allocate_data(entries * 8, 32);
        let function = ctx.os.registry.function_stub(dtor.0, dtor.1);
        ctx.memory.fill(table, entries * 8, 0)?;
        ctx.memory.write_u32(table + 8 + 4, function)?;
        Ok(table)
    };
    let lib = "nn_boss";
    let task_setting_dtor = (lib, TASK_SETTING_DTOR.name);
    let vtables = VTables {
        title: make(2, (lib, TITLE_DTOR.name))?,
        account: make(2, (lib, ACCOUNT_DTOR.name))?,
        task: make(2, (lib, TASK_DTOR.name))?,
        privileged_task: make(3, (INTERNAL_LIBRARY, PRIVILEGED_TASK_DTOR.name))?,
        almighty_task: make(3, (lib, ALMIGHTY_TASK_DTOR.name))?,
        task_setting: make(4, task_setting_dtor)?,
        net_task_setting: make(4, task_setting_dtor)?,
        nbdl_task_setting: make(5, task_setting_dtor)?,
        raw_ul_task_setting: make(5, (INTERNAL_LIBRARY, RAW_UL_TASK_SETTING_DTOR.name))?,
        raw_dl_task_setting: make(5, task_setting_dtor)?,
        play_report_setting: make(5, (lib, PLAY_REPORT_SETTING_DTOR.name))?,
        storage: make(2, (lib, STORAGE_DTOR.name))?,
        almighty_storage: make(3, (lib, STORAGE_DTOR.name))?,
        ns_data: make(2, (lib, NS_DATA_DTOR.name))?,
    };
    ctx.os.registry.commit(ctx.memory)?;
    ctx.os.boss.vtables = Some(vtables);
    Ok(vtables)
}

/// `boss_new`: `this`, or an object of `size` bytes from the default heap with the library's
/// header in front.
fn object(ctx: &mut HleContext<'_>, this: u32, size: u32) -> Result<u32, HleError> {
    if this != 0 {
        return Ok(this);
    }
    let base = exp_api::default_heap_alloc(ctx, size + 8, 8);
    if base == 0 {
        return Ok(0);
    }
    ctx.memory.write_u32(base, BOSS_MEM_MAGIC)?;
    ctx.memory.write_u32(base + 4, size)?;
    Ok(base + 8)
}

/// `boss_delete`: frees an object `boss_new` made.
fn delete(ctx: &mut HleContext<'_>, object: u32) -> Result<(), HleError> {
    if object == 0 {
        return Ok(());
    }
    let base = object - 8;
    if ctx.memory.read_u32(base)? != BOSS_MEM_MAGIC {
        // Cemu logs this and frees anyway; the block is not one of the heap's then.
        log::warn!("nn_boss: freeing {object:#010x}, which the library did not allocate");
        return Ok(());
    }
    exp_api::default_heap_free(ctx, base);
    Ok(())
}

/// The bytes of the C string at `address` without its terminator, or `None` when it does not
/// fit `capacity` bytes with the terminator (`CafeString::CanHoldString`).
fn fitting(memory: &Memory, address: u32, capacity: u32) -> Result<Option<Vec<u8>>, HleError> {
    let mut bytes = Vec::new();
    for offset in 0..capacity {
        match memory.read_u8(address + offset)? {
            0 => return Ok(Some(bytes)),
            byte => bytes.push(byte),
        }
    }
    Ok(None)
}

/// `CafeString<capacity>::assign`: the string, cut to fit, with its terminator.
fn assign(memory: &mut Memory, at: u32, capacity: u32, text: &[u8]) -> Result<(), HleError> {
    let len = text.len().min(capacity as usize - 1);
    memory.write_bytes(at, &text[..len])?;
    memory.write_u8(at + len as u32, 0)?;
    Ok(())
}

/// `assign` of the guest C string at `source` (any length).
fn assign_from(memory: &mut Memory, at: u32, capacity: u32, source: u32) -> Result<(), HleError> {
    let mut bytes = Vec::new();
    for offset in 0..capacity {
        match memory.read_u8(source + offset)? {
            0 => break,
            byte => bytes.push(byte),
        }
    }
    assign(memory, at, capacity, &bytes)
}

/// The text of a `CafeString` field, up to its terminator.
fn field_text(memory: &Memory, at: u32, capacity: u32) -> Result<Vec<u8>, HleError> {
    let mut bytes = Vec::new();
    for offset in 0..capacity {
        match memory.read_u8(at + offset)? {
            0 => break,
            byte => bytes.push(byte),
        }
    }
    Ok(bytes)
}

// Library.

#[hle_export(lib = "nn_boss", name = "Initialize__Q2_2nn4bossFv")]
fn initialize(ctx: &mut HleContext<'_>) -> u32 {
    if ctx.os.boss.init_counter == 0 {
        ctx.os.boss.initialized = true;
    }
    ctx.os.boss.init_counter += 1;
    0
}

#[hle_export(lib = "nn_boss", name = "IsInitialized__Q2_2nn4bossFv")]
fn is_initialized(ctx: &mut HleContext<'_>) -> u32 {
    u32::from(ctx.os.boss.initialized)
}

#[hle_export(lib = "nn_boss", name = "Finalize__Q2_2nn4bossFv")]
fn finalize(ctx: &mut HleContext<'_>) {
    let boss = &mut ctx.os.boss;
    if boss.init_counter == 0 {
        log::warn!("nn_boss: Finalize() called without corresponding Initialize()");
    }
    if boss.init_counter == 1 {
        boss.initialized = false;
    }
    boss.init_counter -= 1;
}

#[hle_export(lib = "nn_boss", name = "GetBossState__Q2_2nn4bossFv")]
fn get_boss_state(_ctx: &mut HleContext<'_>) -> u32 {
    BOSS_STATE
}

// TitleID, TaskID, Title, DataName, DirectoryName, Account.

#[hle_export(lib = "nn_boss", name = "__ct__Q3_2nn4boss7TitleIDFv")]
fn title_id_ctor(ctx: &mut HleContext<'_>, this: u32) -> Result<u32, HleError> {
    title_id_ctor_from(ctx, this, 0)
}

#[hle_export(lib = "nn_boss", name = "__ct__Q3_2nn4boss7TitleIDFUL")]
fn title_id_ctor_from(ctx: &mut HleContext<'_>, this: u32, title: u64) -> Result<u32, HleError> {
    let this = object(ctx, this, 8)?;
    ctx.memory.write_u64(this, title)?;
    Ok(this)
}

#[hle_export(lib = "nn_boss", name = "__ct__Q3_2nn4boss7TitleIDFRCQ3_2nn4boss7TitleID")]
fn title_id_ctor_copy(ctx: &mut HleContext<'_>, this: u32, other: u32) -> Result<u32, HleError> {
    let title = ctx.memory.read_u64(other)?;
    title_id_ctor_from(ctx, this, title)
}

#[hle_export(lib = "nn_boss", name = "__ne__Q3_2nn4boss7TitleIDCFRCQ3_2nn4boss7TitleID")]
fn title_id_ne(ctx: &mut HleContext<'_>, this: u32, other: u32) -> Result<bool, HleError> {
    Ok(ctx.memory.read_u64(this)? != ctx.memory.read_u64(other)?)
}

#[hle_export(lib = "nn_boss", name = "__ct__Q3_2nn4boss6TaskIDFv")]
fn task_id_ctor(ctx: &mut HleContext<'_>, this: u32) -> Result<u32, HleError> {
    let this = object(ctx, this, TASK_ID_SIZE)?;
    ctx.memory.write_u8(this, 0)?;
    Ok(this)
}

#[hle_export(lib = "nn_boss", name = "__ct__Q3_2nn4boss6TaskIDFPCc")]
fn task_id_ctor_from(ctx: &mut HleContext<'_>, this: u32, id: u32) -> Result<u32, HleError> {
    let this = object(ctx, this, TASK_ID_SIZE)?;
    assign_from(ctx.memory, this, TASK_ID_SIZE, id)?;
    Ok(this)
}

/// `nn::boss::Title`: account ID, title ID, vtable.
#[hle_export(lib = "nn_boss", name = "__ct__Q3_2nn4boss5TitleFv")]
fn title_ctor(ctx: &mut HleContext<'_>, this: u32) -> Result<u32, HleError> {
    let vtable = vtables(ctx)?.title;
    let this = object(ctx, this, 0x18)?;
    ctx.memory.fill(this, 0x18, 0)?;
    ctx.memory.write_u32(this + 0x10, vtable)?;
    Ok(this)
}

#[hle_export(lib = "nn_boss", name = "__dt__Q3_2nn4boss5TitleFv")]
fn title_dtor(ctx: &mut HleContext<'_>, this: u32, options: u32) -> Result<(), HleError> {
    if this != 0 && options & 1 != 0 {
        delete(ctx, this)?;
    }
    Ok(())
}

#[hle_export(lib = "nn_boss", name = "__ct__Q3_2nn4boss8DataNameFv")]
fn data_name_ctor(ctx: &mut HleContext<'_>, this: u32) -> Result<u32, HleError> {
    let this = object(ctx, this, DATA_NAME_SIZE)?;
    ctx.memory.fill(this, DATA_NAME_SIZE, 0)?;
    Ok(this)
}

/// `operator const char*`: the name is the object itself.
#[hle_export(lib = "nn_boss", name = "__opPCc__Q3_2nn4boss8DataNameCFv")]
fn data_name_text(_ctx: &mut HleContext<'_>, this: u32) -> u32 {
    this
}

#[hle_export(lib = "nn_boss", name = "__ct__Q3_2nn4boss13DirectoryNameFv")]
fn directory_name_ctor(ctx: &mut HleContext<'_>, this: u32) -> Result<u32, HleError> {
    let this = object(ctx, this, DIRECTORY_NAME_SIZE)?;
    ctx.memory.fill(this, DIRECTORY_NAME_SIZE, 0)?;
    Ok(this)
}

#[hle_export(lib = "nn_boss", name = "__opPCc__Q3_2nn4boss13DirectoryNameCFv")]
fn directory_name_text(_ctx: &mut HleContext<'_>, this: u32) -> u32 {
    this
}

/// `nn::boss::Account`: account ID, vtable.
#[hle_export(lib = "nn_boss", name = "__ct__Q3_2nn4boss7AccountFUi")]
fn account_ctor(ctx: &mut HleContext<'_>, this: u32, account: u32) -> Result<u32, HleError> {
    let vtable = vtables(ctx)?.account;
    let this = object(ctx, this, 8)?;
    ctx.memory.write_u32(this, account)?;
    ctx.memory.write_u32(this + 4, vtable)?;
    Ok(this)
}

#[hle_export(lib = "nn_boss", name = "__dt__Q3_2nn4boss7AccountFv")]
fn account_dtor(ctx: &mut HleContext<'_>, this: u32, options: u32) -> Result<(), HleError> {
    title_dtor(ctx, this, options)
}

// Task settings.

/// `TaskSetting::InitializeSetting`.
fn initialize_setting(memory: &mut Memory, this: u32) -> Result<(), HleError> {
    memory.fill(this, setting::CLEARED, 0)?;
    memory.write_u32(this + setting::PERSISTENT_ID, 0)?;
    memory.write_u32(this + setting::UKN08, 0)?;
    memory.write_u32(this + setting::UKN0C, 0)?;
    memory.write_u8(this + setting::PRIORITY, 125)?;
    memory.write_u32(this + setting::INTERVAL_B, 28800)?;
    memory.write_u32(this + setting::LIFE_TIME_HIGH, 0)?;
    memory.write_u32(this + setting::LIFE_TIME_LOW, 0x76_A700)?;
    Ok(())
}

/// `TaskSetting::ctor` of an object of `size` bytes, with `vtable`.
fn task_setting_init(
    ctx: &mut HleContext<'_>,
    this: u32,
    size: u32,
    vtable: u32,
) -> Result<u32, HleError> {
    let this = object(ctx, this, size)?;
    ctx.memory.write_u32(this + setting::VTABLE, vtable)?;
    initialize_setting(ctx.memory, this)?;
    Ok(this)
}

/// `NetTaskSetting::ctor`: a task setting with a 120 s HTTP timeout.
fn net_task_setting_init(
    ctx: &mut HleContext<'_>,
    this: u32,
    size: u32,
    vtable: u32,
) -> Result<u32, HleError> {
    let this = task_setting_init(ctx, this, size, vtable)?;
    ctx.memory.write_u32(this + setting::HTTP_TIMEOUT, 120)?;
    Ok(this)
}

/// `RawUlTaskSetting::ctor`.
fn raw_ul_task_setting_init(
    ctx: &mut HleContext<'_>,
    this: u32,
    size: u32,
    vtable: u32,
) -> Result<u32, HleError> {
    let this = net_task_setting_init(ctx, this, size, vtable)?;
    ctx.memory.fill(this + setting::RAW_UL_UKN, 12, 0)?;
    ctx.memory.fill(this + setting::RAW_UL_SPACE, 0x200, 0)?;
    Ok(this)
}

#[hle_export(lib = "nn_boss", name = "__ct__Q3_2nn4boss11TaskSettingFv")]
fn task_setting_ctor(ctx: &mut HleContext<'_>, this: u32) -> Result<u32, HleError> {
    let vtable = vtables(ctx)?.task_setting;
    task_setting_init(ctx, this, setting::SIZE, vtable)
}

/// Also the destructor of the net, NBDL and raw download settings.
#[hle_export(lib = "nn_boss", name = "__dt__Q3_2nn4boss11TaskSettingFv")]
fn task_setting_dtor(ctx: &mut HleContext<'_>, this: u32, options: u32) -> Result<(), HleError> {
    if options & 1 != 0 {
        delete(ctx, this)?;
    }
    Ok(())
}

/// Cemu registers `TaskSetting::IsPrivileged` under this name: whether the setting is of a
/// privileged type (raw download 1 or 9, play log upload).
#[hle_export(lib = "nn_boss", name = "Initialize__Q3_2nn4boss11TaskSettingFPCcUi")]
fn task_setting_is_privileged(ctx: &mut HleContext<'_>, this: u32) -> Result<bool, HleError> {
    let task_type = ctx.memory.read_u16(this + setting::TASK_TYPE)?;
    Ok(matches!(task_type, TASK_TYPE_RAW_DL_1 | TASK_TYPE_RAW_DL_9 | TASK_TYPE_PLAY_LOG_UPLOAD))
}

#[hle_export(lib = "nn_boss", name = "__ct__Q3_2nn4boss14NetTaskSettingFv")]
fn net_task_setting_ctor(ctx: &mut HleContext<'_>, this: u32) -> Result<u32, HleError> {
    let vtable = vtables(ctx)?.net_task_setting;
    net_task_setting_init(ctx, this, setting::SIZE, vtable)
}

#[hle_export(lib = "nn_boss", name = "__dt__Q3_2nn4boss14NetTaskSettingFv")]
fn net_task_setting_dtor(
    ctx: &mut HleContext<'_>,
    this: u32,
    options: u32,
) -> Result<(), HleError> {
    task_setting_dtor(ctx, this, options)
}

/// Copies the 512-byte service token.
#[hle_export(lib = "nn_boss", name = "SetServiceToken__Q3_2nn4boss14NetTaskSettingFPCUc")]
fn net_task_setting_set_service_token(
    ctx: &mut HleContext<'_>,
    this: u32,
    token: u32,
) -> Result<u32, HleError> {
    let mut bytes = vec![0; SERVICE_TOKEN_SIZE as usize];
    ctx.memory.read_bytes(token, &mut bytes)?;
    ctx.memory.write_bytes(this + setting::SERVICE_TOKEN, &bytes)?;
    Ok(SUCCESS)
}

/// Up to three built-in CA certificates.
#[hle_export(lib = "nn_boss", name = "AddInternalCaCert__Q3_2nn4boss14NetTaskSettingFSc")]
fn net_task_setting_add_internal_ca_cert(
    ctx: &mut HleContext<'_>,
    this: u32,
    certificate: u8,
) -> Result<u32, HleError> {
    for slot in 0..3 {
        let at = this + setting::INTERNAL_CA_CERT + slot;
        if ctx.memory.read_u8(at)? == 0 {
            ctx.memory.write_u8(at, certificate)?;
            return Ok(SUCCESS);
        }
    }
    log::debug!("nn_boss: AddInternalCaCert: cannot store more than 3 certificates");
    Ok(CERTIFICATES_FULL)
}

#[hle_export(lib = "nn_boss", name = "SetInternalClientCert__Q3_2nn4boss14NetTaskSettingFSc")]
fn net_task_setting_set_internal_client_cert(
    ctx: &mut HleContext<'_>,
    this: u32,
    certificate: u8,
) -> Result<(), HleError> {
    ctx.memory.write_u8(this + setting::INTERNAL_CLIENT_CERT, certificate)?;
    Ok(())
}

#[hle_export(lib = "nn_boss", name = "__ct__Q3_2nn4boss15NbdlTaskSettingFv")]
fn nbdl_task_setting_ctor(ctx: &mut HleContext<'_>, this: u32) -> Result<u32, HleError> {
    let vtable = vtables(ctx)?.nbdl_task_setting;
    net_task_setting_init(ctx, this, setting::SIZE, vtable)
}

#[hle_export(lib = "nn_boss", name = "__dt__Q3_2nn4boss15NbdlTaskSettingFv")]
fn nbdl_task_setting_dtor(
    ctx: &mut HleContext<'_>,
    this: u32,
    options: u32,
) -> Result<(), HleError> {
    task_setting_dtor(ctx, this, options)
}

/// `Initialize(bossCode, directorySizeLimit, bossDirectory)`; the directory is optional.
#[hle_export(lib = "nn_boss", name = "Initialize__Q3_2nn4boss15NbdlTaskSettingFPCcLT1")]
fn nbdl_task_setting_initialize(
    ctx: &mut HleContext<'_>,
    this: u32,
    boss_code: u32,
    size_limit: u64,
    directory: u32,
) -> Result<u32, HleError> {
    let code = match boss_code {
        0 => None,
        _ => fitting(ctx.memory, boss_code, BOSS_CODE_SIZE)?,
    };
    let Some(code) = code else { return Ok(INVALID_PARAM) };
    let directory = match directory {
        0 => None,
        _ => match fitting(ctx.memory, directory, DIRECTORY_NAME_SIZE)? {
            Some(name) => Some(name),
            None => return Ok(INVALID_PARAM),
        },
    };
    assign(ctx.memory, this + setting::NBDL_BOSS_CODE, BOSS_CODE_SIZE, &code)?;
    if let Some(directory) = directory {
        assign(ctx.memory, this + setting::NBDL_DIRECTORY, DIRECTORY_NAME_SIZE, &directory)?;
    }
    ctx.memory.write_u32(this + setting::NBDL_LIMIT_HIGH, (size_limit >> 32) as u32)?;
    ctx.memory.write_u32(this + setting::NBDL_LIMIT_LOW, size_limit as u32)?;
    ctx.memory.write_u16(this + setting::TASK_TYPE, TASK_TYPE_NBDL)?;
    Ok(SUCCESS)
}

#[hle_export(lib = "nn_boss", name = "SetFileName__Q3_2nn4boss15NbdlTaskSettingFPCc")]
fn nbdl_task_setting_set_file_name(
    ctx: &mut HleContext<'_>,
    this: u32,
    name: u32,
) -> Result<u32, HleError> {
    let name = match name {
        0 => None,
        _ => fitting(ctx.memory, name, FILE_NAME_SIZE)?,
    };
    let Some(name) = name else { return Ok(INVALID_PARAM) };
    assign(ctx.memory, this + setting::NBDL_FILE_NAME, FILE_NAME_SIZE, &name)?;
    Ok(SUCCESS)
}

/// `RawUlTaskSetting::dtor` (a to-do in Cemu: frees nothing), in its vtable.
#[hle_export(lib = "shocora", name = "__shocora_nn_boss_RawUlTaskSetting_dtor")]
fn raw_ul_task_setting_dtor(_ctx: &mut HleContext<'_>) {
    log::debug!("nn::boss::RawUlTaskSetting::dtor() is todo");
}

#[hle_export(lib = "nn_boss", name = "__ct__Q3_2nn4boss16RawDlTaskSettingFv")]
fn raw_dl_task_setting_ctor(ctx: &mut HleContext<'_>, this: u32) -> Result<u32, HleError> {
    let vtable = vtables(ctx)?.raw_dl_task_setting;
    net_task_setting_init(ctx, this, setting::SIZE, vtable)
}

#[hle_export(lib = "nn_boss", name = "__dt__Q3_2nn4boss16RawDlTaskSettingFv")]
fn raw_dl_task_setting_dtor(
    ctx: &mut HleContext<'_>,
    this: u32,
    options: u32,
) -> Result<(), HleError> {
    task_setting_dtor(ctx, this, options)
}

/// `Initialize(url, newArrival, led, fileName, bossDirectory)`: the file name is optional
/// (`rawcontent.dat`), the directory is not.
#[hle_export(lib = "nn_boss", name = "Initialize__Q3_2nn4boss16RawDlTaskSettingFPCcbT2N21")]
fn raw_dl_task_setting_initialize(
    ctx: &mut HleContext<'_>,
    this: u32,
    url: u32,
    new_arrival: bool,
    led: bool,
    file_name: u32,
    directory: u32,
) -> Result<u32, HleError> {
    let url = match url {
        0 => None,
        _ => fitting(ctx.memory, url, URL_SIZE)?,
    };
    let Some(url) = url else { return Ok(INVALID_PARAM) };
    log::debug!("RawDlTaskSetting::Initialize url: {}", String::from_utf8_lossy(&url));
    let file_name = match file_name {
        0 => b"rawcontent.dat".to_vec(),
        _ => match fitting(ctx.memory, file_name, FILE_NAME_SIZE)? {
            Some(name) => name,
            None => return Ok(INVALID_PARAM),
        },
    };
    let directory = match directory {
        0 => None,
        _ => fitting(ctx.memory, directory, DIRECTORY_NAME_SIZE)?,
    };
    let Some(directory) = directory else { return Ok(INVALID_PARAM) };

    assign(ctx.memory, this + setting::URL, URL_SIZE, &url)?;
    assign(ctx.memory, this + setting::RAW_DL_FILE_NAME, FILE_NAME_SIZE, &file_name)?;
    assign(ctx.memory, this + setting::RAW_DL_DIRECTORY, DIRECTORY_NAME_SIZE, &directory)?;
    ctx.memory.write_u8(this + setting::RAW_DL_NEW_ARRIVAL, u8::from(new_arrival))?;
    ctx.memory.write_u8(this + setting::RAW_DL_LED, u8::from(led))?;
    ctx.memory.write_u16(this + setting::TASK_TYPE, TASK_TYPE_RAW_DL_3)?;
    Ok(SUCCESS)
}

#[hle_export(lib = "nn_boss", name = "__ct__Q3_2nn4boss17PlayReportSettingFv")]
fn play_report_setting_ctor(ctx: &mut HleContext<'_>, this: u32) -> Result<u32, HleError> {
    let vtable = vtables(ctx)?.play_report_setting;
    let this = raw_ul_task_setting_init(ctx, this, setting::PLAY_REPORT_SIZE, vtable)?;
    ctx.memory.fill(this + setting::REPORT_BUFFER, 16, 0)?;
    Ok(this)
}

/// Cemu frees the report buffer here, not the setting itself.
#[hle_export(lib = "nn_boss", name = "__dt__Q3_2nn4boss17PlayReportSettingFv")]
fn play_report_setting_dtor(
    ctx: &mut HleContext<'_>,
    this: u32,
    options: u32,
) -> Result<(), HleError> {
    raw_ul_task_setting_dtor(ctx);
    if options & 1 != 0 {
        let buffer = ctx.memory.read_u32(this + setting::REPORT_BUFFER)?;
        delete(ctx, buffer)?;
    }
    Ok(())
}

/// `Initialize(buffer, size)`: a play report of up to 0x19000 bytes.
#[hle_export(lib = "nn_boss", name = "Initialize__Q3_2nn4boss17PlayReportSettingFPvUi")]
fn play_report_setting_initialize(
    ctx: &mut HleContext<'_>,
    this: u32,
    buffer: u32,
    size: u32,
) -> Result<(), HleError> {
    if buffer == 0 || size == 0 || size > 0x19000 {
        log::debug!("nn::boss::PlayReportSetting::Initialize: invalid parameter");
        return Ok(());
    }
    ctx.memory.write_u8(buffer, 0)?;
    ctx.memory.write_u16(this + setting::TASK_TYPE, TASK_TYPE_PLAY_REPORT)?;
    let mode = ctx.memory.read_u8(this + setting::MODE)?;
    ctx.memory.write_u8(this + setting::MODE, mode | 3)?;
    let option = ctx.memory.read_u32(this + setting::RAW_UL_OPTION)?;
    ctx.memory.write_u32(this + setting::RAW_UL_OPTION, option | 2)?;
    let permission = ctx.memory.read_u8(this + setting::PERMISSION)?;
    ctx.memory.write_u8(this + setting::PERMISSION, permission | 0xA)?;
    ctx.memory.write_u32(this + setting::REPORT_BUFFER, buffer)?;
    ctx.memory.write_u32(this + setting::REPORT_SIZE, size)?;
    ctx.memory.fill(this + setting::REPORT_UKN, 8, 0)?;
    net_task_setting_add_internal_ca_cert(ctx, this, 102)?;
    net_task_setting_set_internal_client_cert(ctx, this, 1)?;
    Ok(())
}

/// Report values are not kept (a to-do in Cemu).
#[hle_export(lib = "nn_boss", name = "Set__Q3_2nn4boss17PlayReportSettingFPCcUi")]
fn play_report_setting_set(_ctx: &mut HleContext<'_>, _this: u32, _key: u32, _value: u32) -> bool {
    true
}

// Tasks.

/// `Task::ctor*`: no persistent ID, an empty task ID and title ID.
fn task_init(ctx: &mut HleContext<'_>, this: u32, vtable: u32) -> Result<u32, HleError> {
    let this = object(ctx, this, task::SIZE)?;
    ctx.memory.write_u32(this + task::PERSISTENT_ID, 0)?;
    ctx.memory.write_u32(this + task::VTABLE, vtable)?;
    ctx.memory.write_u8(this + task::TASK_ID, 0)?;
    ctx.memory.write_u64(this + task::TITLE_ID, 0)?;
    Ok(this)
}

#[hle_export(lib = "nn_boss", name = "Initialize__Q3_2nn4boss4TaskFPCcUi")]
fn task_initialize(
    ctx: &mut HleContext<'_>,
    this: u32,
    task_id: u32,
    persistent_id: u32,
) -> Result<u32, HleError> {
    let id = match task_id {
        0 => None,
        _ => fitting(ctx.memory, task_id, TASK_ID_SIZE)?,
    };
    let Some(id) = id else { return Ok(INVALID_PARAM) };
    ctx.memory.write_u32(this + task::PERSISTENT_ID, persistent_id)?;
    assign(ctx.memory, this + task::TASK_ID, TASK_ID_SIZE, &id)?;
    Ok(SUCCESS)
}

/// The account in `slot` (0: none).
#[hle_export(lib = "nn_boss", name = "Initialize__Q3_2nn4boss4TaskFUcPCc")]
fn task_initialize_slot(
    ctx: &mut HleContext<'_>,
    this: u32,
    slot: u8,
    task_id: u32,
) -> Result<u32, HleError> {
    let persistent_id = match slot {
        0 => 0,
        super::ACCOUNT_SLOT => PERSISTENT_ID,
        _ => 0,
    };
    task_initialize(ctx, this, task_id, persistent_id)
}

#[hle_export(lib = "nn_boss", name = "Initialize__Q3_2nn4boss4TaskFPCc")]
fn task_initialize_id(ctx: &mut HleContext<'_>, this: u32, task_id: u32) -> Result<u32, HleError> {
    task_initialize(ctx, this, task_id, 0)
}

#[hle_export(lib = "nn_boss", name = "__ct__Q3_2nn4boss4TaskFUcPCc")]
fn task_ctor_slot(
    ctx: &mut HleContext<'_>,
    this: u32,
    slot: u8,
    task_id: u32,
) -> Result<u32, HleError> {
    let vtable = vtables(ctx)?.task;
    let this = task_init(ctx, this, vtable)?;
    task_initialize_slot(ctx, this, slot, task_id)?;
    Ok(this)
}

#[hle_export(lib = "nn_boss", name = "__ct__Q3_2nn4boss4TaskFPCcUi")]
fn task_ctor_id_account(
    ctx: &mut HleContext<'_>,
    this: u32,
    task_id: u32,
    persistent_id: u32,
) -> Result<u32, HleError> {
    let vtable = vtables(ctx)?.task;
    let this = task_init(ctx, this, vtable)?;
    task_initialize(ctx, this, task_id, persistent_id)?;
    Ok(this)
}

#[hle_export(lib = "nn_boss", name = "__ct__Q3_2nn4boss4TaskFPCc")]
fn task_ctor_id(ctx: &mut HleContext<'_>, this: u32, task_id: u32) -> Result<u32, HleError> {
    task_ctor_id_account(ctx, this, task_id, 0)
}

#[hle_export(lib = "nn_boss", name = "__ct__Q3_2nn4boss4TaskFv")]
fn task_ctor(ctx: &mut HleContext<'_>, this: u32) -> Result<u32, HleError> {
    let vtable = vtables(ctx)?.task;
    let this = task_init(ctx, this, vtable)?;
    ctx.memory.fill(this + task::TASK_ID, TASK_ID_SIZE, 0)?;
    Ok(this)
}

#[hle_export(lib = "nn_boss", name = "__dt__Q3_2nn4boss4TaskFv")]
fn task_dtor(ctx: &mut HleContext<'_>, this: u32, options: u32) -> Result<(), HleError> {
    if options & 1 != 0 {
        delete(ctx, this)?;
    }
    Ok(())
}

/// `PrivilegedTask::dtor`, in its vtable.
#[hle_export(lib = "shocora", name = "__shocora_nn_boss_PrivilegedTask_dtor")]
fn privileged_task_dtor(ctx: &mut HleContext<'_>, this: u32, options: u32) -> Result<(), HleError> {
    if this != 0 {
        task_dtor(ctx, this, options)?;
    }
    Ok(())
}

#[hle_export(lib = "nn_boss", name = "__ct__Q3_2nn4boss12AlmightyTaskFv")]
fn almighty_task_ctor(ctx: &mut HleContext<'_>, this: u32) -> Result<u32, HleError> {
    let vtables = vtables(ctx)?;
    let this = task_ctor(ctx, this)?;
    ctx.memory.write_u32(this + task::VTABLE, vtables.privileged_task)?;
    ctx.memory.write_u32(this + task::VTABLE, vtables.almighty_task)?;
    Ok(this)
}

#[hle_export(lib = "nn_boss", name = "__dt__Q3_2nn4boss12AlmightyTaskFv")]
fn almighty_task_dtor(ctx: &mut HleContext<'_>, this: u32, options: u32) -> Result<(), HleError> {
    privileged_task_dtor(ctx, this, options)
}

/// `Initialize(titleId, taskId, accountId)`: a task of another title.
#[hle_export(
    lib = "nn_boss",
    name = "Initialize__Q3_2nn4boss12AlmightyTaskFQ3_2nn4boss7TitleIDPCcUi"
)]
fn almighty_task_initialize(
    ctx: &mut HleContext<'_>,
    this: u32,
    title: u32,
    task_id: u32,
    account: u32,
) -> Result<u32, HleError> {
    if this == 0 {
        return Ok(INVALID_PARAM);
    }
    let title = ctx.memory.read_u64(title)?;
    ctx.memory.write_u32(this + task::PERSISTENT_ID, account)?;
    ctx.memory.write_u64(this + task::TITLE_ID, title)?;
    assign_from(ctx.memory, this + task::TASK_ID, TASK_ID_SIZE, task_id)?;
    Ok(SUCCESS)
}

/// `BossGetPersistentId`: the given one, or the current account's.
const fn persistent_id_or_current(persistent_id: u32) -> u32 {
    if persistent_id != 0 { persistent_id } else { PERSISTENT_ID }
}

/// The task's key (its ID) and persistent ID, as the request sends them.
fn task_request(memory: &Memory, this: u32) -> Result<(Vec<u8>, u32), HleError> {
    let persistent_id = persistent_id_or_current(memory.read_u32(this + task::PERSISTENT_ID)?);
    Ok((field_text(memory, this + task::TASK_ID, TASK_ID_SIZE)?, persistent_id))
}

/// The daemon's look: a task ready for a daemon period has run, and failed without a network.
fn run_due_tasks(ctx: &mut HleContext<'_>) {
    let now = ctx.os.timebase.ticks_since_boot();
    for task in ctx.os.boss.tasks.values_mut() {
        if task.state == TaskState::Ready && now >= task.ready_at + DAEMON_PERIOD_TICKS {
            task.state = TaskState::Done;
            task.turn_state = turn::DONE_ERROR;
            task.content_length = 0;
        }
    }
}

/// `RegisteredTask::Run`.
fn make_ready(ctx: &mut HleContext<'_>, key: &[u8]) {
    let now = ctx.os.timebase.ticks_since_boot();
    if let Some(task) = ctx.os.boss.tasks.get_mut(key) {
        task.turn_state = turn::READY;
        task.state = TaskState::Ready;
        task.ready_at = now;
    }
}

#[hle_export(lib = "nn_boss", name = "Run__Q3_2nn4boss4TaskFb")]
fn task_run(ctx: &mut HleContext<'_>, this: u32, _foreground: bool) -> Result<u32, HleError> {
    // `nn::ac::IsApplicationConnected` says yes, so a foreground run is not refused with
    // 0xA0223A00 (not connected); the daemon finds there is no network.
    let (key, _) = task_request(ctx.memory, this)?;
    if ctx.os.boss.tasks.contains_key(&key) {
        log::info!("IOSU-Boss: Running task {}", String::from_utf8_lossy(&key));
        make_ready(ctx, &key);
    } else {
        log::info!(
            "IOSU-Boss: Trying to run task {} which has not been registered",
            String::from_utf8_lossy(&key)
        );
    }
    Ok(SUCCESS)
}

#[hle_export(lib = "nn_boss", name = "StartScheduling__Q3_2nn4boss4TaskFb")]
fn task_start_scheduling(
    ctx: &mut HleContext<'_>,
    this: u32,
    immediately: u8,
) -> Result<u32, HleError> {
    let (key, _) = task_request(ctx.memory, this)?;
    if immediately == 0 {
        log::debug!(
            "IOSU-Boss: Unsupported StartScheduling called for task {}",
            String::from_utf8_lossy(&key)
        );
        return Ok(SUCCESS);
    }
    // Cemu runs the task once rather than on a schedule.
    let state = ctx.os.boss.tasks.get(&key).map(|task| task.state);
    match state {
        Some(TaskState::Stopped | TaskState::Initial) => make_ready(ctx, &key),
        Some(_) => log::debug!(
            "StartScheduleTask(): No support for scheduling tasks that aren't in stopped state"
        ),
        None => {}
    }
    Ok(SUCCESS)
}

/// Scheduling is not emulated, so there is nothing to stop.
#[hle_export(lib = "nn_boss", name = "StopScheduling__Q3_2nn4boss4TaskFv")]
fn task_stop_scheduling(_ctx: &mut HleContext<'_>, _this: u32) -> u32 {
    SUCCESS
}

#[hle_export(lib = "nn_boss", name = "IsRegistered__Q3_2nn4boss4TaskCFv")]
fn task_is_registered(ctx: &mut HleContext<'_>, this: u32) -> Result<bool, HleError> {
    let (key, _) = task_request(ctx.memory, this)?;
    Ok(ctx.os.boss.tasks.contains_key(&key))
}

/// `Wait(timeout, waitState)`: whether the task got to the state (`Done`, 1) before the timeout
/// (seconds, 0 for none). The daemon finishes a task in one look, so the wait ends at once.
#[hle_export(lib = "nn_boss", name = "Wait__Q3_2nn4boss4TaskFUiQ3_2nn4boss13TaskWaitState")]
fn task_wait(
    ctx: &mut HleContext<'_>,
    this: u32,
    _timeout: u32,
    wait_state: u32,
) -> Result<bool, HleError> {
    let (key, _) = task_request(ctx.memory, this)?;
    let Some(task) = ctx.os.boss.tasks.get_mut(&key) else { return Ok(false) };
    if wait_state != 1 {
        log::info!("IOSU-Boss: Unknown task wait state {wait_state}");
        return Ok(false);
    }
    if task.state == TaskState::Ready {
        task.state = TaskState::Done;
        task.turn_state = turn::DONE_ERROR;
    }
    Ok(task.state == TaskState::Done)
}

/// `Register` and `RegisterForImmediateRun`: the first 0xC00 bytes of the setting, under the
/// task's ID. A task registered twice keeps its first setting.
fn register(ctx: &mut HleContext<'_>, this: u32, setting_address: u32) -> Result<u32, HleError> {
    if setting_address == 0 {
        log::debug!("nn_boss_Task_Register - crash workaround (fix me)");
        return Ok(0);
    }
    let (key, persistent_id) = task_request(ctx.memory, this)?;
    let mut settings = vec![0; setting::CORE_SIZE as usize];
    ctx.memory.read_bytes(setting_address, &mut settings)?;
    if settings[..4] == [0; 4] {
        settings[..4].copy_from_slice(&persistent_id.to_be_bytes());
    }
    let id = this + task::TASK_ID;
    let mut task_id = [0; TASK_ID_SIZE as usize];
    ctx.memory.read_bytes(id, &mut task_id)?;
    settings[0x20..0x28].copy_from_slice(&task_id);
    if ctx.os.boss.tasks.contains_key(&key) {
        log::debug!("IOSU-Boss: Task {} is already registered", String::from_utf8_lossy(&key));
        return Ok(SUCCESS);
    }
    ctx.os.boss.tasks.insert(key, RegisteredTask { settings, ..RegisteredTask::default() });
    Ok(SUCCESS)
}

#[hle_export(lib = "nn_boss", name = "Register__Q3_2nn4boss4TaskFRQ3_2nn4boss11TaskSetting")]
fn task_register(ctx: &mut HleContext<'_>, this: u32, setting: u32) -> Result<u32, HleError> {
    register(ctx, this, setting)
}

#[hle_export(
    lib = "nn_boss",
    name = "RegisterForImmediateRun__Q3_2nn4boss4TaskFRCQ3_2nn4boss11TaskSetting"
)]
fn task_register_for_immediate_run(
    ctx: &mut HleContext<'_>,
    this: u32,
    setting: u32,
) -> Result<u32, HleError> {
    register(ctx, this, setting)
}

#[hle_export(lib = "nn_boss", name = "Unregister__Q3_2nn4boss4TaskFv")]
fn task_unregister(ctx: &mut HleContext<'_>, this: u32) -> Result<u32, HleError> {
    let (key, _) = task_request(ctx.memory, this)?;
    ctx.os.boss.tasks.remove(&key);
    Ok(SUCCESS)
}

/// A query about a registered task: writes the execution count (always 1) and returns `value`
/// of the task, or `None` for an unregistered one (0xA021F900: the caller gets 0).
fn task_query<T>(
    ctx: &mut HleContext<'_>,
    this: u32,
    count_out: u32,
    value: impl FnOnce(&RegisteredTask) -> T,
) -> Result<Option<T>, HleError> {
    run_due_tasks(ctx);
    let (key, _) = task_request(ctx.memory, this)?;
    let Some(task) = ctx.os.boss.tasks.get(&key) else {
        return Ok(None);
    };
    let value = value(task);
    if count_out != 0 {
        ctx.memory.write_u32(count_out, 1)?;
    }
    Ok(Some(value))
}

#[hle_export(lib = "nn_boss", name = "GetTurnState__Q3_2nn4boss4TaskCFPUi")]
fn task_get_turn_state(
    ctx: &mut HleContext<'_>,
    this: u32,
    count_out: u32,
) -> Result<u32, HleError> {
    let state = task_query(ctx, this, count_out, |task| task.turn_state)?;
    Ok(state.unwrap_or(turn::UNKNOWN))
}

#[hle_export(lib = "nn_boss", name = "GetContentLength__Q3_2nn4boss4TaskCFPUi")]
fn task_get_content_length(
    ctx: &mut HleContext<'_>,
    this: u32,
    count_out: u32,
) -> Result<u64, HleError> {
    let length = task_query(ctx, this, count_out, |task| task.content_length)?;
    Ok(length.map_or(0, u64::from))
}

/// The content length: Cemu does not track the download's progress.
#[hle_export(lib = "nn_boss", name = "GetProcessedLength__Q3_2nn4boss4TaskCFPUi")]
fn task_get_processed_length(
    ctx: &mut HleContext<'_>,
    this: u32,
    count_out: u32,
) -> Result<u64, HleError> {
    task_get_content_length(ctx, this, count_out)
}

#[hle_export(lib = "nn_boss", name = "GetHttpStatusCode__Q3_2nn4boss4TaskCFPUi")]
fn task_get_http_status_code(
    ctx: &mut HleContext<'_>,
    this: u32,
    count_out: u32,
) -> Result<u32, HleError> {
    let status = task_query(ctx, this, count_out, |task| task.http_status)?;
    Ok(status.map_or(0, |status| status as u32))
}

// Storage.

/// `/vol/storage_mlc01/usr/boss/<high>/<low>/user/common` of the running title.
fn boss_root(ctx: &HleContext<'_>) -> String {
    let title = ctx.os.title_id;
    format!(
        "/vol/storage_mlc01/usr/boss/{:08x}/{:08x}/user/common",
        title >> 32,
        title & 0xFFFF_FFFF
    )
}

/// Makes `path` and the directories above it, as `fs::create_directories`.
fn make_dirs(ctx: &mut HleContext<'_>, path: &str) {
    let mut at = String::new();
    for part in path.split('/').filter(|part| !part.is_empty()) {
        at.push('/');
        at.push_str(part);
        if ctx.iosu.fsa.stat(&at).is_err() {
            let _ = ctx.iosu.fsa.make_dir(&at);
        }
    }
}

/// A storage's `fad.db`: the names and file IDs of what it holds.
const FAD_ENTRIES: usize = 512;
const FAD_ENTRY_SIZE: usize = 0x38;
const FAD_FILE_SIZE: usize = 8 + FAD_ENTRIES * FAD_ENTRY_SIZE;

/// `StorageDatabase::Load`: the storage's directory is made if missing; `None` without a
/// `fad.db` (`STORAGE_NOT_EXIST`).
fn load_fad(ctx: &mut HleContext<'_>, directory: &[u8], persistent_id: u32) -> Option<Vec<u8>> {
    let dir =
        format!("{}/{persistent_id:08x}/{}", boss_root(ctx), String::from_utf8_lossy(directory));
    make_dirs(ctx, &dir);
    let mut data = ctx.iosu.fsa.vfs().read(&format!("{dir}/fad.db")).ok()?;
    data.resize(FAD_FILE_SIZE, 0);
    Some(data)
}

/// The FAD entries in use: `(file name, file ID)`, up to the first free one.
fn fad_entries(fad: &[u8]) -> impl Iterator<Item = (&[u8], u32)> {
    fad[8..]
        .as_chunks::<FAD_ENTRY_SIZE>()
        .0
        .iter()
        .map(|entry| {
            let name = &entry[..0x20];
            let name = &name[..name.iter().position(|&b| b == 0).unwrap_or(0x20)];
            (name, u32::from_be_bytes([entry[0x20], entry[0x21], entry[0x22], entry[0x23]]))
        })
        .take_while(|(_, id)| *id != 0)
}

/// The storage's directory name, kind and persistent ID.
fn storage_request(memory: &Memory, this: u32) -> Result<(Vec<u8>, u32, u32), HleError> {
    let name = field_text(memory, this + storage::NAME, DIRECTORY_NAME_SIZE)?;
    let kind = memory.read_u32(this + storage::KIND)?;
    let persistent_id = persistent_id_or_current(memory.read_u32(this + storage::PERSISTENT_ID)?);
    Ok((name, kind, persistent_id))
}

fn storage_init(ctx: &mut HleContext<'_>, this: u32, vtable: u32) -> Result<u32, HleError> {
    let this = object(ctx, this, storage::SIZE)?;
    ctx.memory.write_u32(this + storage::VTABLE, vtable)?;
    ctx.memory.write_u64(this + storage::TITLE_ID, 0)?;
    Ok(this)
}

#[hle_export(lib = "nn_boss", name = "__ct__Q3_2nn4boss7StorageFv")]
fn storage_ctor(ctx: &mut HleContext<'_>, this: u32) -> Result<u32, HleError> {
    let vtable = vtables(ctx)?.storage;
    storage_init(ctx, this, vtable)
}

/// Also the destructor of `AlmightyStorage`.
#[hle_export(lib = "nn_boss", name = "__dt__Q3_2nn4boss7StorageFv")]
fn storage_dtor(ctx: &mut HleContext<'_>, this: u32, options: u32) -> Result<(), HleError> {
    storage_finalize(ctx, this)?;
    if options & 1 != 0 {
        delete(ctx, this)?;
    }
    Ok(())
}

#[hle_export(
    lib = "nn_boss",
    name = "Initialize__Q3_2nn4boss7StorageFPCcUiQ3_2nn4boss11StorageKind"
)]
fn storage_initialize(
    ctx: &mut HleContext<'_>,
    this: u32,
    name: u32,
    account: u32,
    kind: u32,
) -> Result<u32, HleError> {
    if name == 0 {
        return Ok(INVALID_PARAM);
    }
    ctx.memory.write_u32(this + storage::KIND, kind)?;
    ctx.memory.write_u64(this + storage::TITLE_ID, 0)?;
    assign_from(ctx.memory, this + storage::NAME, DIRECTORY_NAME_SIZE, name)?;
    ctx.memory.write_u32(this + storage::PERSISTENT_ID, account)?;
    Ok(SUCCESS)
}

#[hle_export(lib = "nn_boss", name = "Initialize__Q3_2nn4boss7StorageFPCcQ3_2nn4boss11StorageKind")]
fn storage_initialize_common(
    ctx: &mut HleContext<'_>,
    this: u32,
    name: u32,
    kind: u32,
) -> Result<u32, HleError> {
    storage_initialize(ctx, this, name, 0, kind)
}

/// Clears the whole object, vtable included (as Cemu).
#[hle_export(lib = "nn_boss", name = "Finalize__Q3_2nn4boss7StorageFv")]
fn storage_finalize(ctx: &mut HleContext<'_>, this: u32) -> Result<(), HleError> {
    ctx.memory.fill(this, storage::SIZE, 0)?;
    Ok(())
}

/// An NBDL storage exists once its directory does; Cemu takes other kinds for existing.
#[hle_export(lib = "nn_boss", name = "Exist__Q3_2nn4boss7StorageCFv")]
fn storage_exist(ctx: &mut HleContext<'_>, this: u32) -> Result<bool, HleError> {
    let (name, kind, persistent_id) = storage_request(ctx.memory, this)?;
    if kind != STORAGE_NBDL {
        log::debug!("IOSU-Boss: Unhandled storage kind {kind}");
        return Ok(true);
    }
    let dir = format!("{}/{persistent_id:08x}/{}", boss_root(ctx), String::from_utf8_lossy(&name));
    Ok(ctx.iosu.fsa.stat(&dir).is_ok())
}

/// `GetDataList(names, max, count, start)`: the names in the storage's `fad.db`.
#[hle_export(
    lib = "nn_boss",
    name = "GetDataList__Q3_2nn4boss7StorageCFPQ3_2nn4boss8DataNameUiPUiT2"
)]
fn storage_get_data_list(
    ctx: &mut HleContext<'_>,
    this: u32,
    list: u32,
    max: u32,
    count_out: u32,
    _start: u32,
) -> Result<u32, HleError> {
    let (name, _, persistent_id) = storage_request(ctx.memory, this)?;
    let Some(fad) = load_fad(ctx, &name, persistent_id) else {
        return Ok(DATA_LIST_FAILED);
    };
    let names: Vec<Vec<u8>> =
        fad_entries(&fad).take(max as usize).map(|(name, _)| name.to_vec()).collect();
    for (index, name) in (0..).zip(&names) {
        let at = list + index * DATA_NAME_SIZE;
        ctx.memory.fill(at, DATA_NAME_SIZE, 0)?;
        ctx.memory.write_bytes(at, name)?;
    }
    if count_out != 0 {
        ctx.memory.write_u32(count_out, names.len() as u32)?;
    }
    Ok(SUCCESS)
}

#[hle_export(lib = "nn_boss", name = "__ct__Q3_2nn4boss15AlmightyStorageFv")]
fn almighty_storage_ctor(ctx: &mut HleContext<'_>, this: u32) -> Result<u32, HleError> {
    let vtables = vtables(ctx)?;
    let this = storage_init(ctx, this, vtables.storage)?;
    ctx.memory.write_u32(this + storage::VTABLE, vtables.almighty_storage)?;
    Ok(this)
}

#[hle_export(
    lib = "nn_boss",
    name = "Initialize__Q3_2nn4boss15AlmightyStorageFQ3_2nn4boss7TitleIDPCcUiQ3_2nn4boss11StorageKind"
)]
fn almighty_storage_initialize(
    ctx: &mut HleContext<'_>,
    this: u32,
    title: u32,
    name: u32,
    account: u32,
    kind: u32,
) -> Result<u32, HleError> {
    if this == 0 {
        return Ok(INVALID_PARAM);
    }
    let title = ctx.memory.read_u64(title)?;
    ctx.memory.write_u32(this + storage::PERSISTENT_ID, account)?;
    ctx.memory.write_u32(this + storage::KIND, kind)?;
    ctx.memory.write_u64(this + storage::TITLE_ID, title)?;
    assign_from(ctx.memory, this + storage::NAME, DIRECTORY_NAME_SIZE, name)?;
    Ok(SUCCESS)
}

// NsData.

#[hle_export(lib = "nn_boss", name = "__ct__Q3_2nn4boss6NsDataFv")]
fn ns_data_ctor(ctx: &mut HleContext<'_>, this: u32) -> Result<u32, HleError> {
    let vtables = vtables(ctx)?;
    let this = object(ctx, this, ns_data::SIZE)?;
    ctx.memory.write_u32(this + ns_data::VTABLE, vtables.ns_data)?;
    ctx.memory.fill(this + ns_data::NAME, DATA_NAME_SIZE, 0)?;
    storage_init(ctx, this + ns_data::STORAGE, vtables.storage)?;
    ctx.memory.write_u64(this + ns_data::SEEK, 0)?;
    Ok(this)
}

#[hle_export(lib = "nn_boss", name = "__dt__Q3_2nn4boss6NsDataFv")]
fn ns_data_dtor(ctx: &mut HleContext<'_>, this: u32, options: u32) -> Result<(), HleError> {
    storage_dtor(ctx, this + ns_data::STORAGE, 0)?;
    if options & 1 != 0 {
        delete(ctx, this)?;
    }
    Ok(())
}

/// `Initialize(storage, name)`: a copy of the storage; a raw download's file may go unnamed
/// (`rawcontent.dat`).
#[hle_export(lib = "nn_boss", name = "Initialize__Q3_2nn4boss6NsDataFRCQ3_2nn4boss7StoragePCc")]
fn ns_data_initialize(
    ctx: &mut HleContext<'_>,
    this: u32,
    source: u32,
    name: u32,
) -> Result<u32, HleError> {
    let kind = ctx.memory.read_u32(source + storage::KIND)?;
    if name == 0 && kind != STORAGE_RAW_DL {
        return Ok(INVALID_PARAM);
    }
    let mut copy = vec![0; storage::SIZE as usize];
    ctx.memory.read_bytes(source, &mut copy)?;
    ctx.memory.write_bytes(this + ns_data::STORAGE, &copy)?;
    if name != 0 {
        assign_from(ctx.memory, this + ns_data::NAME, DATA_NAME_SIZE, name)?;
    } else {
        assign(ctx.memory, this + ns_data::NAME, DATA_NAME_SIZE, b"rawcontent.dat")?;
    }
    ctx.memory.write_u64(this + ns_data::SEEK, 0)?;
    Ok(SUCCESS)
}

/// `NsDataAccessor::Open`: the host path of the data file, or the failure.
fn open_ns_data(ctx: &mut HleContext<'_>, this: u32) -> Result<Result<String, u32>, HleError> {
    let (directory, _, persistent_id) = storage_request(ctx.memory, this + ns_data::STORAGE)?;
    let name = field_text(ctx.memory, this + ns_data::NAME, DATA_NAME_SIZE)?;
    let Some(fad) = load_fad(ctx, &directory, persistent_id) else {
        return Ok(Err(STORAGE_NOT_EXIST));
    };
    let entry = if name.is_empty() {
        None
    } else {
        fad_entries(&fad).find(|(entry, _)| *entry == name.as_slice()).map(|(_, id)| id)
    };
    let Some(id) = entry else { return Ok(Err(FAD_ENTRY_NOT_EXIST)) };
    Ok(Ok(format!("{}/data/{}/{id:08x}", boss_root(ctx), String::from_utf8_lossy(&directory))))
}

#[hle_export(lib = "nn_boss", name = "Exist__Q3_2nn4boss6NsDataCFv")]
fn ns_data_exist(ctx: &mut HleContext<'_>, this: u32) -> Result<u32, HleError> {
    let Ok(path) = open_ns_data(ctx, this)? else { return Ok(0) };
    let exists = ctx.iosu.fsa.stat(&path).is_ok();
    if !exists {
        log::warn!("BOSS: File exists in FAD cache but not on disk {path}");
    }
    Ok(u32::from(exists))
}

/// The data file's size, or the failure.
fn ns_data_size(ctx: &mut HleContext<'_>, this: u32) -> Result<Result<u64, u32>, HleError> {
    let path = match open_ns_data(ctx, this)? {
        Ok(path) => path,
        Err(result) => return Ok(Err(result)),
    };
    Ok(ctx.iosu.fsa.vfs().metadata(&path).map(|meta| meta.size).map_err(|_| PLACEHOLDER_ERROR))
}

#[hle_export(lib = "nn_boss", name = "GetSize__Q3_2nn4boss6NsDataCFv")]
fn ns_data_get_size(ctx: &mut HleContext<'_>, this: u32) -> Result<u64, HleError> {
    Ok(ns_data_size(ctx, this)?.unwrap_or(0))
}

/// Not kept by Cemu either.
#[hle_export(lib = "nn_boss", name = "GetCreatedTime__Q3_2nn4boss6NsDataCFv")]
fn ns_data_get_created_time(_ctx: &mut HleContext<'_>, _this: u32) -> u64 {
    log::debug!("nn_boss.NsData_GetCreatedTime() not implemented. Returning 0");
    0
}

/// `Read(sizeOut, buffer, length)` from the read position, which moves on.
#[hle_export(lib = "nn_boss", name = "Read__Q3_2nn4boss6NsDataFPLPvUi")]
fn ns_data_read_with_size(
    ctx: &mut HleContext<'_>,
    this: u32,
    size_out: u32,
    buffer: u32,
    length: u32,
) -> Result<u32, HleError> {
    let path = match open_ns_data(ctx, this)? {
        Ok(path) => path,
        Err(result) => return Ok(result),
    };
    let offset = ctx.memory.read_u64(this + ns_data::SEEK)?;
    // The whole buffer is written, past the end of the file with zeros.
    let mut data = vec![0; length as usize];
    let read = ctx.iosu.fsa.vfs().read_at(&path, offset, &mut data).unwrap_or(0);
    ctx.memory.write_bytes(buffer, &data)?;
    ctx.memory.write_u64(this + ns_data::SEEK, offset + read as u64)?;
    if size_out != 0 {
        ctx.memory.write_u64(size_out, read as u64)?;
    }
    Ok(SUCCESS)
}

#[hle_export(lib = "nn_boss", name = "Read__Q3_2nn4boss6NsDataFPvUi")]
fn ns_data_read(
    ctx: &mut HleContext<'_>,
    this: u32,
    buffer: u32,
    length: u32,
) -> Result<u32, HleError> {
    ns_data_read_with_size(ctx, this, 0, buffer, length)
}

/// `Seek(position, base)`: from the start (0), the read position (1) or the end (2).
#[hle_export(lib = "nn_boss", name = "Seek__Q3_2nn4boss6NsDataFLQ3_2nn4boss12PositionBase")]
fn ns_data_seek(
    ctx: &mut HleContext<'_>,
    this: u32,
    position: i64,
    base: u32,
) -> Result<u32, HleError> {
    let at = this + ns_data::SEEK;
    let seek = match base {
        0 => position as u64,
        1 => ctx.memory.read_u64(at)?.wrapping_add(position as u64),
        2 => ns_data_get_size(ctx, this)?.wrapping_add(position as u64),
        _ => {
            log::warn!("nn_boss: NsData::Seek with unknown base {base}");
            return Ok(SUCCESS);
        }
    };
    ctx.memory.write_u64(at, seek)?;
    Ok(SUCCESS)
}

/// Removes the data file. Cemu drops its FAD entry from the loaded list only, which the next
/// load reads back from `fad.db`.
fn delete_ns_data(ctx: &mut HleContext<'_>, this: u32) -> Result<u32, HleError> {
    let path = match open_ns_data(ctx, this)? {
        Ok(path) => path,
        Err(result) => return Ok(result),
    };
    if ctx.iosu.fsa.remove(&path).is_err() {
        log::warn!("Failed to delete BOSS file {path}");
    }
    Ok(SUCCESS)
}

#[hle_export(lib = "nn_boss", name = "DeleteRealFile__Q3_2nn4boss6NsDataFv")]
fn ns_data_delete_real_file(ctx: &mut HleContext<'_>, this: u32) -> Result<u32, HleError> {
    delete_ns_data(ctx, this)
}

#[hle_export(lib = "nn_boss", name = "DeleteRealFileWithHistory__Q3_2nn4boss6NsDataFv")]
fn ns_data_delete_real_file_with_history(
    ctx: &mut HleContext<'_>,
    this: u32,
) -> Result<u32, HleError> {
    delete_ns_data(ctx, this)
}

pub const EXPORTS: &[HleExport] = &[
    INITIALIZE,
    IS_INITIALIZED,
    FINALIZE,
    GET_BOSS_STATE,
    TITLE_ID_CTOR,
    TITLE_ID_CTOR_FROM,
    TITLE_ID_CTOR_COPY,
    TITLE_ID_NE,
    TASK_ID_CTOR,
    TASK_ID_CTOR_FROM,
    TITLE_CTOR,
    TITLE_DTOR,
    DATA_NAME_CTOR,
    DATA_NAME_TEXT,
    DIRECTORY_NAME_CTOR,
    DIRECTORY_NAME_TEXT,
    ACCOUNT_CTOR,
    ACCOUNT_DTOR,
    TASK_SETTING_CTOR,
    TASK_SETTING_DTOR,
    TASK_SETTING_IS_PRIVILEGED,
    NET_TASK_SETTING_CTOR,
    NET_TASK_SETTING_DTOR,
    NET_TASK_SETTING_SET_SERVICE_TOKEN,
    NET_TASK_SETTING_ADD_INTERNAL_CA_CERT,
    NET_TASK_SETTING_SET_INTERNAL_CLIENT_CERT,
    NBDL_TASK_SETTING_CTOR,
    NBDL_TASK_SETTING_DTOR,
    NBDL_TASK_SETTING_INITIALIZE,
    NBDL_TASK_SETTING_SET_FILE_NAME,
    RAW_UL_TASK_SETTING_DTOR,
    RAW_DL_TASK_SETTING_CTOR,
    RAW_DL_TASK_SETTING_DTOR,
    RAW_DL_TASK_SETTING_INITIALIZE,
    PLAY_REPORT_SETTING_CTOR,
    PLAY_REPORT_SETTING_DTOR,
    PLAY_REPORT_SETTING_INITIALIZE,
    PLAY_REPORT_SETTING_SET,
    TASK_INITIALIZE,
    TASK_INITIALIZE_SLOT,
    TASK_INITIALIZE_ID,
    TASK_CTOR_SLOT,
    TASK_CTOR_ID_ACCOUNT,
    TASK_CTOR_ID,
    TASK_CTOR,
    TASK_DTOR,
    PRIVILEGED_TASK_DTOR,
    ALMIGHTY_TASK_CTOR,
    ALMIGHTY_TASK_DTOR,
    ALMIGHTY_TASK_INITIALIZE,
    TASK_RUN,
    TASK_START_SCHEDULING,
    TASK_STOP_SCHEDULING,
    TASK_IS_REGISTERED,
    TASK_WAIT,
    TASK_REGISTER,
    TASK_REGISTER_FOR_IMMEDIATE_RUN,
    TASK_UNREGISTER,
    TASK_GET_TURN_STATE,
    TASK_GET_CONTENT_LENGTH,
    TASK_GET_PROCESSED_LENGTH,
    TASK_GET_HTTP_STATUS_CODE,
    STORAGE_CTOR,
    STORAGE_DTOR,
    STORAGE_INITIALIZE,
    STORAGE_INITIALIZE_COMMON,
    STORAGE_FINALIZE,
    STORAGE_EXIST,
    STORAGE_GET_DATA_LIST,
    ALMIGHTY_STORAGE_CTOR,
    ALMIGHTY_STORAGE_INITIALIZE,
    NS_DATA_CTOR,
    NS_DATA_DTOR,
    NS_DATA_INITIALIZE,
    NS_DATA_EXIST,
    NS_DATA_GET_SIZE,
    NS_DATA_GET_CREATED_TIME,
    NS_DATA_READ_WITH_SIZE,
    NS_DATA_READ,
    NS_DATA_SEEK,
    NS_DATA_DELETE_REAL_FILE,
    NS_DATA_DELETE_REAL_FILE_WITH_HISTORY,
];
