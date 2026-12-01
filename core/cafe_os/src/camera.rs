//! `camera`: the GamePad camera, which hands back the surfaces the title gives it.
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                            ▲▲▲▲▲▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ title opens the    │   │ camera.rs                │   │ "frame decoded"    │
//! │ camera, submits    │──►│ ──────────────────────── │──►│ callbacks at 60 Hz │
//! │ surfaces           │   │ GamePad camera           │   │                    │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! As Cemu's `camera.cpp`: there is no picture, but every 1/60 s each open camera returns its
//! oldest submitted surface through the title's handler (type 0, "frame decoded"), so titles
//! that wait for frames go on. Terms such as HLE, JIT or shader are explained in
//! `docs/guide/wiiu_term.md`.
use std::collections::VecDeque;

use wiiu_hle_macros::hle_export;

use crate::{
    CafeOs,
    hle::{HleContext, HleError, HleExport, callback::GuestCall},
};

const SUCCESS: i32 = 0;
const INVALID_HANDLE: i32 = -8;
/// Callback parameter blocks per camera: one per surface waiting to come back.
const PARAM_SLOTS: u32 = 32;
/// `CAMCallbackParam`: type, image, size, 0.
const PARAM_SIZE: u32 = 16;
/// 1/60 s in timebase ticks.
const FRAME_TICKS: u64 = wiiu_peripherals::timebase::FREQUENCY / 60;

/// One camera the title created.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Default)]
pub struct Camera {
    handler: u32,
    open: bool,
    /// Parameter blocks of the submitted surfaces, oldest first.
    queue: VecDeque<u32>,
    /// `PARAM_SLOTS` parameter blocks in guest memory.
    params: u32,
    next_slot: u32,
}

/// The cameras, by handle - 1.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Default)]
pub struct CameraState {
    cameras: Vec<Option<Camera>>,
    next_frame: u64,
}

fn camera<'a>(ctx: &'a mut HleContext<'_>, handle: i32) -> Option<&'a mut Camera> {
    let index = usize::try_from(handle).ok()?.checked_sub(1)?;
    ctx.os.camera.cameras.get_mut(index)?.as_mut()
}

#[hle_export(lib = "camera", name = "CAMGetMemReq")]
fn cam_get_mem_req(_ctx: &mut HleContext<'_>, _info: u32) -> i32 {
    1024
}

#[hle_export(lib = "camera", name = "CAMCheckMemSegmentation")]
fn cam_check_mem_segmentation(_ctx: &mut HleContext<'_>, _base: u32, _size: u32) -> i32 {
    SUCCESS
}

/// `CAMInit(id, info, error)`: a new camera with the handler at `info + 0x14`.
#[hle_export(lib = "camera", name = "CAMInit")]
fn cam_init(ctx: &mut HleContext<'_>, _id: u32, info: u32, error: u32) -> Result<i32, HleError> {
    let handler = ctx.memory.read_u32(info + 0x14)?;
    // Hunter's Trophy 2 does not boot unless this is set (Cemu's note).
    ctx.memory.write_u32(error, 0)?;
    let params = ctx.os.registry.allocate_data(PARAM_SLOTS * PARAM_SIZE, 16);
    let camera = Camera { handler, params, ..Camera::default() };
    let cameras = &mut ctx.os.camera.cameras;
    let index = match cameras.iter().position(Option::is_none) {
        Some(free) => {
            cameras[free] = Some(camera);
            free
        }
        None => {
            cameras.push(Some(camera));
            cameras.len() - 1
        }
    };
    Ok(i32::try_from(index + 1).unwrap_or(INVALID_HANDLE))
}

#[hle_export(lib = "camera", name = "CAMExit")]
fn cam_exit(ctx: &mut HleContext<'_>, handle: i32) -> i32 {
    if camera(ctx, handle).is_none() {
        return INVALID_HANDLE;
    }
    #[allow(clippy::cast_sign_loss, reason = "checked above")]
    let index = handle as usize - 1;
    ctx.os.camera.cameras[index] = None;
    SUCCESS
}

#[hle_export(lib = "camera", name = "CAMOpen")]
fn cam_open(ctx: &mut HleContext<'_>, handle: i32) -> i32 {
    camera(ctx, handle).map_or(INVALID_HANDLE, |camera| {
        camera.open = true;
        SUCCESS
    })
}

#[hle_export(lib = "camera", name = "CAMClose")]
fn cam_close(ctx: &mut HleContext<'_>, handle: i32) -> i32 {
    camera(ctx, handle).map_or(INVALID_HANDLE, |camera| {
        camera.open = false;
        SUCCESS
    })
}

/// `CAMSubmitTargetSurface(handle, surface)`: `surface` holds the size, then the image.
#[hle_export(lib = "camera", name = "CAMSubmitTargetSurface")]
fn cam_submit_target_surface(
    ctx: &mut HleContext<'_>,
    handle: i32,
    surface: u32,
) -> Result<i32, HleError> {
    let (size, image) = (ctx.memory.read_u32(surface)?, ctx.memory.read_u32(surface + 4)?);
    let Some(camera) = camera(ctx, handle) else { return Ok(INVALID_HANDLE) };
    let param = camera.params + camera.next_slot * PARAM_SIZE;
    camera.next_slot = (camera.next_slot + 1) % PARAM_SLOTS;
    if camera.queue.len() >= PARAM_SLOTS as usize {
        camera.queue.pop_front();
    }
    camera.queue.push_back(param);
    for (i, word) in [0, image, size, 0].into_iter().enumerate() {
        ctx.memory.write_u32(param + 4 * i as u32, word)?;
    }
    Ok(SUCCESS)
}

impl CafeOs {
    /// Every 1/60 s, each open camera's oldest surface goes back to its handler.
    pub(crate) fn camera_tick(&mut self) {
        if self.camera.cameras.is_empty() {
            return;
        }
        let now = self.timebase.ticks_since_boot();
        if now < self.camera.next_frame {
            return;
        }
        self.camera.next_frame = now + FRAME_TICKS;
        for camera in self.camera.cameras.iter_mut().flatten() {
            if !camera.open || camera.handler == 0 {
                continue;
            }
            if let Some(param) = camera.queue.pop_front() {
                self.callbacks.push(GuestCall { function: camera.handler, args: vec![param] });
            }
        }
    }
}

pub const EXPORTS: &[HleExport] = &[
    CAM_GET_MEM_REQ,
    CAM_CHECK_MEM_SEGMENTATION,
    CAM_INIT,
    CAM_EXIT,
    CAM_OPEN,
    CAM_CLOSE,
    CAM_SUBMIT_TARGET_SURFACE,
];

#[cfg(test)]
mod tests {
    use crate::hle::test_env::{SCRATCH, TestEnv};

    /// Intent: a submitted surface comes back through the handler, as in Cemu.
    /// Pass: after a tick the handler is queued with a block naming the surface.
    #[test]
    fn submitted_surface_comes_back() {
        let mut env = TestEnv::new();
        let (info, surface, error) = (SCRATCH, SCRATCH + 0x40, SCRATCH + 0x80);
        env.memory.write_u32(info + 0x14, 0x0200_1000).unwrap();
        env.memory.write_u32(surface, 0x1000).unwrap();
        env.memory.write_u32(surface + 4, 0x3000_0000).unwrap();
        let handle = env.call("camera", "CAMInit", &[0, info, error]);
        assert_eq!(handle, 1);
        assert_eq!(env.call("camera", "CAMOpen", &[handle]), 0);
        assert_eq!(env.call("camera", "CAMSubmitTargetSurface", &[handle, surface]), 0);
        let before = env.os.callbacks.pending();
        env.os.camera_tick();
        assert_eq!(env.os.callbacks.pending(), before + 1);
        assert_eq!(env.call("camera", "CAMExit", &[handle]), 0);
        assert_eq!(env.call("camera", "CAMOpen", &[handle]) as i32, -8);
    }
}
