// `fido`: builds that can talk to USB security keys through ctap-hid-fido2.
// It links libudev on Linux; the static release links libudev-zero (see
// .forgejo/workflows/release.yml). Windows lets only administrators open FIDO
// devices directly, so it goes through webauthn.dll instead (seckey/win.rs).
// Keep this in step with the target table in Cargo.toml.
fn main() {
    println!("cargo::rustc-check-cfg=cfg(fido)");
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if os == "macos" || os == "linux" {
        println!("cargo::rustc-cfg=fido");
    }
}
