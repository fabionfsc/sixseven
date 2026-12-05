use std::sync::atomic::{AtomicU64, Ordering};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Graphics::Direct3D12::{ID3D12Device, ID3D12Fence};
use windows::Win32::Graphics::Dxgi::DXGI_ERROR_DEVICE_REMOVED;
use windows::Win32::System::Threading::WaitForSingleObject;

use super::frame_log;

#[derive(Clone, Copy)]
pub(crate) enum FenceOperation {
    Mapping,
    RelayLanding,
    RelayCopyReadback,
    RelayDirectReadback,
    ShaderReadback,
    SettleSubmissions,
    SynchronousSubmission,
    TextureUpload,
    #[cfg(feature = "diagnostics")]
    Replay,
}

pub(super) const WAIT_COLUMNS: [&str; 9] = [
    "fence_mapping_us",
    "fence_relay_landing_us",
    "fence_relay_copy_readback_us",
    "fence_relay_direct_readback_us",
    "fence_shader_readback_us",
    "fence_settle_submissions_us",
    "fence_synchronous_submission_us",
    "fence_texture_upload_us",
    "fence_replay_us",
];

pub(super) static FENCE_WAIT_US: [AtomicU64; WAIT_COLUMNS.len()] =
    [const { AtomicU64::new(0) }; WAIT_COLUMNS.len()];

impl FenceOperation {
    fn label(self) -> &'static str {
        match self {
            Self::Mapping => "mapping queue",
            Self::RelayLanding => "relay landing",
            Self::RelayCopyReadback => "relay copy-queue readback",
            Self::RelayDirectReadback => "relay direct-queue readback",
            Self::ShaderReadback => "shader-write readback",
            Self::SettleSubmissions => "settling in-flight submissions",
            Self::SynchronousSubmission => "synchronous submission",
            Self::TextureUpload => "texture upload queue",
            #[cfg(feature = "diagnostics")]
            Self::Replay => "replay submission",
        }
    }
}

fn checked_fence_value(
    completed: u64,
    device_status: impl FnOnce() -> windows::core::Result<()>,
) -> windows::core::Result<u64> {
    if completed == u64::MAX {
        device_status()?;
        return Err(DXGI_ERROR_DEVICE_REMOVED.into());
    }
    Ok(completed)
}

pub(crate) fn completed_fence(device: &ID3D12Device, fence: &ID3D12Fence) -> windows::core::Result<u64> {
    // SAFETY: both queries only read live D3D12 objects.
    unsafe { checked_fence_value(fence.GetCompletedValue(), || device.GetDeviceRemovedReason()) }
}

/// The caller owns the event or serializes access to it for this fence.
pub(crate) fn wait_for_fence(
    device: &ID3D12Device,
    fence: &ID3D12Fence,
    target: u64,
    event: HANDLE,
    operation: FenceOperation,
) -> windows::core::Result<()> {
    use windows::Win32::Foundation::{E_FAIL, WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT};

    if completed_fence(device, fence)? >= target {
        return Ok(());
    }
    // SAFETY: a live fence and its serialized event.
    unsafe { fence.SetEventOnCompletion(target, event)? };
    let mut elapsed_us = 0;
    let mut reported = false;
    let result = (|| -> windows::core::Result<()> {
        loop {
            let completed = completed_fence(device, fence)?;
            if completed >= target {
                return Ok(());
            }
            let began = frame_log::timing_start();
            // SAFETY: the caller keeps the event live for the wait.
            let status = unsafe { WaitForSingleObject(event, 250) };
            let waited = match status {
                WAIT_OBJECT_0 | WAIT_TIMEOUT => Ok(()),
                WAIT_FAILED => Err(windows::core::Error::from_thread()),
                _ => Err(E_FAIL.into()),
            };
            if let Some(began) = began {
                let waited_us = began.elapsed().as_micros() as u64;
                FENCE_WAIT_US[operation as usize].fetch_add(waited_us, Ordering::Relaxed);
                elapsed_us += waited_us;
                if !reported && (status == WAIT_TIMEOUT || elapsed_us >= 250_000) {
                    reported = true;
                    tracing::warn!(operation = operation.label(), frame = crate::frame::current(), target, completed_before_poll = completed, elapsed_us, "long D3D12 fence wait");
                }
            }
            waited?;
        }
    })();
    if reported {
        tracing::warn!(operation = operation.label(), frame = crate::frame::current(), target, elapsed_us, success = result.is_ok(), "long D3D12 fence wait ended");
    }
    result
}

#[cfg(test)]
#[test]
fn fence_value_does_not_treat_device_removal_as_completion() {
    use windows::Win32::Graphics::Dxgi::DXGI_ERROR_DEVICE_HUNG;

    assert_eq!(checked_fence_value(5, || panic!("device is available")).unwrap(), 5);
    assert_eq!(checked_fence_value(u64::MAX, || Ok(())).unwrap_err().code(), DXGI_ERROR_DEVICE_REMOVED);
    assert_eq!(checked_fence_value(u64::MAX, || Err(DXGI_ERROR_DEVICE_HUNG.into())).unwrap_err().code(), DXGI_ERROR_DEVICE_HUNG);
}
