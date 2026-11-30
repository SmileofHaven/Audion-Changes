# Windows Widgets Board metadata (manual, one-time)

`build.rs` looks for `Microsoft.Windows.Widgets.winmd` in this directory to
generate Rust bindings for `Microsoft.Windows.Widgets.Providers` (the API
used to implement a Widgets Board provider).

Turns out this ships as a flat `.winmd` after all — it's just not under
`lib\uap10.0\` like most NuGet-projected metadata. It's under a `metadata\`
folder in the package root:

```
microsoft.windowsappsdk.widgets.<version>\metadata\Microsoft.Windows.Widgets.winmd
```

1. Download the NuGet package:
   https://www.nuget.org/api/v2/package/Microsoft.WindowsAppSDK.Widgets
2. Extract the `.nupkg` (it's a zip).
3. Copy `metadata\Microsoft.Windows.Widgets.winmd` from inside it to:
   `src-tauri/vendor/winmd/Microsoft.Windows.Widgets.winmd`
4. Commit it. It's metadata only (small), and vendoring it keeps the build
   reproducible/offline instead of depending on a NuGet fetch at build time.

Until this file is present, `build.rs` skips bindings generation with a
`cargo:warning`, and `src/integrations/widget_provider.rs` will fail to
compile on Windows (it's gated behind the generated bindings). Everything
else in the app builds fine without it.

## Sanity-check after adding it

```
cargo check --target x86_64-pc-windows-msvc
```

If the `--filter` in `build.rs` (`Microsoft.Windows.Widgets.Providers`,
`Microsoft.Windows.Widgets`) pulls in more than expected — WinRT metadata
sometimes drags in cross-namespace type dependencies (e.g. some
`Windows.Foundation` collection type) — widen the filter or add the missing
namespace rather than fighting it; this is normal for a first attempt at a
scoped WinRT projection.
