// sixseven.exe exports `D3D12SDKVersion` and `D3D12SDKPath` (src/agility.rs):
// Direct3D 12 reads them from the process's executable to load Microsoft's
// newer runtime from `D3D12\` beside it (Windows 10). An executable exports
// nothing by itself, so the linker is told to. `d3d12.dll` is delay-loaded:
// imported the usual way it loads before `main`, and would read the version
// before `agility::match_d3d12_core` has set it (Windows 11 without the
// folder would then be asked for a runtime it does not have).
fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let out =
            std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("Cargo output directory"));
        let version = env!("CARGO_PKG_VERSION");
        let major = env!("CARGO_PKG_VERSION_MAJOR");
        let minor = env!("CARGO_PKG_VERSION_MINOR");
        let patch = env!("CARGO_PKG_VERSION_PATCH");
        let revision = env!("CARGO_PKG_VERSION_PRE")
            .strip_prefix("preview.")
            .map_or(0, |number| {
                number.parse::<u16>().expect("Windows preview revision")
            });
        std::fs::write(
            out.join("sixseven-version.h"),
            format!(
                "#define SIXSEVEN_VERSION_PARTS {major},{minor},{patch},{revision}\n\
                     #define SIXSEVEN_FILE_VERSION \"{major}.{minor}.{patch}.{revision}\"\n\
                     #define SIXSEVEN_PRODUCT_VERSION \"{version}\"\n"
            ),
        )
        .expect("write the SixSeven version resource header");
        embed_resource::compile_for(
            "sixseven.rc",
            ["sixseven"],
            embed_resource::ParamsIncludeDirs([out]),
        )
        .manifest_required()
        .expect("embed the SixSeven application resources");
    }
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/EXPORT:D3D12SDKVersion,DATA");
        println!("cargo:rustc-link-arg-bins=/EXPORT:D3D12SDKPath,DATA");
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:d3d12.dll");
        println!("cargo:rustc-link-arg-bins=delayimp.lib");
    }
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=sixseven.rc");
    println!("cargo:rerun-if-changed=../../launcher/sixseven.ico");
}
