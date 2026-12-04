//! The D3D12 Agility SDK exports: Windows 10 support that leaves Windows 11 alone.
//!
//! Windows 10's built-in Direct3D 12 stops at Shader Model 6.5 and refuses
//! the root signatures with directly indexed descriptor heaps that every
//! translated shader uses. With `D3D12SDKVersion` and `D3D12SDKPath` exported,
//! Direct3D 12 loads Microsoft's newer runtime (`D3D12Core.dll`) from a
//! `D3D12` folder beside sixseven.exe (`sixseven get-d3d12` fetches it).
//!
//! The version is not a constant: a version above Windows' own runtime makes
//! Direct3D 12 insist on the redistributable, and without the folder the start
//! fails with `D3D12_ERROR_INVALID_REDIST` (Windows 11, readmet3xt-lab/foxhound#26).
//! So [`match_d3d12_core`] sets it before Direct3D 12 is first used: the
//! version of the `D3D12Core.dll` in the folder when there is one, else
//! Windows' own (System32's `D3D12Core.dll`, at most 614), so Windows 11
//! keeps its own runtime. `d3d12.dll` is delay-loaded (`build.rs`) so that it
//! reads the version set here and not the static's first value.
//!
//! The version matching follows trustno1-coder/VIctory-NVIDIA (apps/victory/src/main.rs,
//! GPL-3.0-or-later), where the same Windows 11 case was solved.

#![allow(non_upper_case_globals)]

use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

use anyhow::Context;

/// Read by Direct3D 12 when `d3d12.dll` loads; set by [`match_d3d12_core`] first.
#[unsafe(no_mangle)]
#[used]
pub static D3D12SDKVersion: AtomicU32 = AtomicU32::new(614);

/// `D3D12SDKPath`'s value: a pointer to a C string.
#[repr(transparent)]
pub struct SdkPath(*const std::ffi::c_char);
// SAFETY: it points at a string literal, never written.
unsafe impl Sync for SdkPath {}

/// Where `D3D12Core.dll` is, from sixseven.exe's folder.
#[unsafe(no_mangle)]
#[used]
pub static D3D12SDKPath: SdkPath = SdkPath(c".\\D3D12\\".as_ptr());

/// The highest version asked for Windows' own runtime: the one this is tested with.
const TESTED: u32 = 614;

/// Reads the runtime's version without loading the DLL.
fn exported_sdk_version(dll: &[u8]) -> Option<u32> {
    let image = sixseven_pe::ImageInfo::parse(dll).ok()?;
    image.is_dll().then_some(())?;
    image
        .read_export_u32(dll, "D3D12SDKVersion")
        .filter(|&version| version != 0)
}

fn app_sdk_version(dll: &[u8]) -> Option<u32> {
    exported_sdk_version(dll).filter(|&version| version >= 600)
}

/// Windows' own runtime's version (System32's `D3D12Core.dll`), at most
/// [`TESTED`]; 4 (the first Agility SDK's) where there is none to read
/// (Windows 10 before 2004 reads no `D3D12SDKVersion` at all).
fn os_runtime() -> u32 {
    let system = std::env::var_os("SystemRoot")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| r"C:\Windows".into());
    std::fs::read(system.join("System32").join("D3D12Core.dll"))
        .ok()
        .and_then(|dll| exported_sdk_version(&dll))
        .map_or(4, |v| v.min(TESTED))
}

/// Asks Direct3D 12 for the version of the `D3D12\D3D12Core.dll` beside this
/// program, or for Windows' own where there is none. First thing in `main`,
/// and again after `sixseven get-d3d12` fetched the file.
pub fn match_d3d12_core() -> Option<u32> {
    let core = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("D3D12").join("D3D12Core.dll")));
    let app_version = match core.as_deref().map(std::fs::read) {
        Some(Ok(bytes)) => {
            let version = app_sdk_version(&bytes);
            if version.is_none() {
                eprintln!(
                    r"D3D12\D3D12Core.dll does not contain a usable Agility SDK version. Using Windows' runtime."
                );
            }
            version
        }
        Some(Err(e)) if e.kind() != std::io::ErrorKind::NotFound => {
            eprintln!(r"Could not read D3D12\D3D12Core.dll: {e}. Using Windows' runtime.");
            None
        }
        _ => None,
    };
    D3D12SDKVersion.store(app_version.unwrap_or_else(os_runtime), Relaxed);
    app_version
}

pub fn check_d3d12(version: Option<u32>) -> anyhow::Result<()> {
    let version = version.context(r"No usable Agility SDK in D3D12\D3D12Core.dll")?;
    println!("Direct3D 12 Agility SDK {version}");
    Ok(())
}

/// `scripts\get-d3d12.ps1`, carried in the program: the release has no scripts.
const FETCH: &str = include_str!("../../../scripts/get-d3d12.ps1");

/// `sixseven get-d3d12`: runs the fetcher into `D3D12` beside this program
/// (the launcher asks first, on Windows 10 without it).
pub fn get_d3d12() -> anyhow::Result<()> {
    let program = std::env::current_exe().context("this program's own path")?;
    let dir = program
        .parent()
        .context("this program's folder")?
        .to_path_buf();
    let script = std::env::temp_dir().join(format!("sixseven-get-d3d12-{}.ps1", std::process::id()));
    std::fs::write(&script, FETCH).with_context(|| format!("writing {}", script.display()))?;
    let status = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(&script)
        .arg("-Dir")
        .arg(&dir)
        .status()
        .context("starting Windows PowerShell");
    let _ = std::fs::remove_file(&script);
    anyhow::ensure!(
        status?.success(),
        "Microsoft's Direct3D 12 runtime did not arrive (see above)"
    );
    check_d3d12(match_d3d12_core())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn os_runtime_never_asks_above_the_tested_version() {
        assert!(os_runtime() <= TESTED);
    }

    #[test]
    fn version_marker_in_a_non_pe_file_is_rejected() {
        let bytes = [0xbd, 0x04, 0xef, 0xfe, 0, 0, 0, 0, 0x6c, 2, 1, 0];
        assert_eq!(app_sdk_version(&bytes), None);
    }
}
