//! Default-heap buffers for GPU copies and shader writes.

use std::sync::atomic::Ordering;

use windows::Win32::Graphics::{Direct3D12::*, Dxgi::Common::DXGI_SAMPLE_DESC};

use super::{Host, MADE, allocate_with_reclaim, mapped, not_resident, resident};

impl Host {
    /// A device-local buffer shaders may write (unordered access) and indirect
    /// execution may read, starting in the common state.
    pub(crate) fn uav_buffer(&self, size: u64) -> Option<ID3D12Resource> {
        let made = self.device_buffer(size, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
        if let Err(e) = &made {
            crate::residency::allocation_error(e);
            tracing::warn!(error = %e, size, "no unordered-access buffer");
        }
        made.ok()
    }

    /// A device-local copy buffer with one reclaim attempt on allocation OOM.
    pub(crate) fn alias_copy_buffer(&self, size: u64) -> Option<ID3D12Resource> {
        let made = allocate_with_reclaim("alias copy buffer", Some(("default", size.max(1))), || {
            self.device_buffer(size, D3D12_RESOURCE_FLAG_NONE)
        });
        if let Err(e) = &made {
            tracing::warn!(error = %e, size, "no alias copy buffer");
        }
        made.ok()
    }

    fn device_buffer(&self, size: u64, flags: D3D12_RESOURCE_FLAGS) -> windows::core::Result<ID3D12Resource> {
        MADE[4].fetch_add(1, Ordering::Relaxed);
        MADE[5].fetch_add(size, Ordering::Relaxed);
        let heap = D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_DEFAULT,
            ..Default::default()
        };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: size.max(1),
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            Flags: flags,
            ..Default::default()
        };
        let mut buffer: Option<ID3D12Resource> = None;
        // SAFETY: plain creation of a device-local buffer.
        unsafe {
            self.device.CreateCommittedResource(
                &heap,
                not_resident(),
                &desc,
                D3D12_RESOURCE_STATE_COMMON,
                None,
                &mut buffer,
            )?;
        }
        let buffer = buffer.ok_or_else(windows::core::Error::empty)?;
        #[cfg(feature = "diagnostics")]
        crate::book::made(&buffer, || {
            if flags == D3D12_RESOURCE_FLAG_NONE { "an alias copy buffer" } else { "an unordered access buffer" }.into()
        });
        resident(&self.device, &buffer)?;
        mapped(&self.device)?;
        Ok(buffer)
    }
}
