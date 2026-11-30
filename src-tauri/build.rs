fn main() {
    // Link libc++ for Android targets — required by native dependencies
    // that compile C++ code (e.g., audio decoders in symphonia/rodio).
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os == "android" {
        println!("cargo:rustc-link-lib=c++_shared");
    }

    if target_os == "windows" {
        generate_widgets_bindings();
    }

    tauri_build::build()
}

// =============================================================================
// Windows Widgets Board bindings
// =============================================================================
// windows-rs does not ship metadata for the Windows App SDK's
// Microsoft.Windows.Widgets.Providers namespace (only core Win32/WinRT).
// That namespace's .winmd is distributed via the "Microsoft.WindowsAppSDK.Widgets"
// NuGet package. We generate Rust bindings from it ourselves via windows-bindgen.
//
// SETUP (one-time, on a Windows dev machine ΓÇö not automatable from this
// sandbox since nuget.org isn't reachable here and this container isn't
// Windows anyway):
//   1. Download the nupkg:
//      https://www.nuget.org/api/v2/package/Microsoft.WindowsAppSDK.Widgets
//   2. It's a zip ΓÇö extract it, find the .winmd under:
//      metadata\Microsoft.Windows.Widgets.winmd
//      (not lib\uap10.0\ ΓÇö this package puts it directly in a metadata/ folder)
//   3. Copy that file to: src-tauri/vendor/winmd/Microsoft.Windows.Widgets.winmd
//      (create the vendor/winmd directory; commit the file ΓÇö it's small and
//      this keeps the build hermetic/offline-capable in CI)
//
// Until that file exists, this step is skipped (with a warning) rather than
// failing the build, so non-widget work on Windows isn't blocked.
// =============================================================================
fn generate_widgets_bindings() {
    let winmd_path = std::path::Path::new("vendor/winmd/Microsoft.Windows.Widgets.winmd");

    if !winmd_path.exists() {
        println!(
            "cargo:warning=Widgets Board bindings skipped: {} not found. \
             See the comment in build.rs for how to obtain it. \
             widget_provider module will fail to compile until this is in place.",
            winmd_path.display()
        );
        return;
    }

    println!("cargo:rerun-if-changed={}", winmd_path.display());

    let out_dir = std::env::var("OUT_DIR").expect("OUT_DIR not set");
    let out_path = std::path::Path::new(&out_dir).join("widgets_bindings.rs");

    windows_bindgen::bindgen([
        "--in",
        "default",
        winmd_path.to_str().expect("winmd path is not valid UTF-8"),
        "--out",
        out_path.to_str().expect("out path is not valid UTF-8"),
        "--filter",
        "Microsoft.Windows.Widgets.Providers",
        "Microsoft.Windows.Widgets",
    ]);

    strip_leading_inner_attributes(&out_path);
    fix_stringmap_reference(&out_path);
}

// windows-bindgen defaults to mapping the *entire* Windows.Foundation.Collections
// namespace to the windows-collections crate (this rule is hardcoded ahead of any
// --reference we could pass — see windows-bindgen's src/lib.rs). But that crate
// only actually contains the generic IMap/IVector/etc. interfaces, not concrete
// runtime classes like StringMap — that one lives in the main `windows` crate
// instead (windows::Foundation::Collections::StringMap, behind the
// "Foundation_Collections" feature, which is enabled in Cargo.toml). Rewrite the
// one wrong path rather than fight bindgen's default namespace mapping.
fn fix_stringmap_reference(path: &std::path::Path) {
    let content = std::fs::read_to_string(path).expect("failed to read generated bindings");
    let fixed = content.replace(
        "windows_collections::StringMap",
        "windows::Foundation::Collections::StringMap",
    );
    if fixed != content {
        std::fs::write(path, fixed).expect("failed to write patched bindings");
    }
}

// windows-bindgen emits a leading block of inner attributes (`#![allow(...)]`)
// written as if this file will be used as a crate root. We instead pull it in
// via `include!()` inside a nested `mod bindings { ... }` in
// widget_provider.rs ΓÇö and Rust does not let inner attributes take effect
// when they arrive through a macro expansion nested inside another item
// (rust-lang/rust#70050). Left in place, that's a hard parse error: "an
// inner attribute is not permitted in this context".
//
// Rather than fight that, strip the leading `#![...]` lines here (they're
// regenerated every build anyway) ΓÇö the same allowances are applied as an
// outer `#[allow(...)]` on the `mod bindings` declaration at the include
// site instead, which achieves the same effect and is unaffected by the
// nested-macro restriction.
fn strip_leading_inner_attributes(path: &std::path::Path) {
    let content = std::fs::read_to_string(path).expect("failed to read generated bindings");

    let mut out_lines: Vec<&str> = Vec::new();
    let mut lines = content.lines().peekable();
    let mut in_leading_region = true;

    while let Some(line) = lines.next() {
        if in_leading_region {
            let trimmed = line.trim_start();
            if trimmed.is_empty() {
                continue; // drop leading blank lines too
            }
            if trimmed.starts_with("//") {
                // windows-bindgen's default output leads with a
                // "// Bindings generated by `windows-bindgen` x.y.z"
                // comment *before* the #![allow(...)] block. Without this
                // check, that comment line would flip in_leading_region to
                // false immediately below, and the attribute block a couple
                // of lines later would never actually get scanned/stripped.
                continue; // drop leading comment lines too
            }
            if trimmed.starts_with("#![") {
                // Multi-line inner attributes are closed by a line whose
                // brackets bring the running depth back to zero ΓÇö track
                // depth across lines rather than assuming it's one line.
                let mut depth: i64 = line.matches('[').count() as i64 - line.matches(']').count() as i64;
                while depth > 0 {
                    match lines.next() {
                        Some(cont) => {
                            depth += cont.matches('[').count() as i64 - cont.matches(']').count() as i64;
                        }
                        None => break,
                    }
                }
                continue;
            }
            in_leading_region = false;
        }
        out_lines.push(line);
    }

    std::fs::write(path, out_lines.join("\n")).expect("failed to write stripped bindings");
}