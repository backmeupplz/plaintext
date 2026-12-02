# Plaintext for Windows

A native WinUI 3 app (Windows App SDK, C#/.NET 10) for Windows 10 2004 and later and Windows 11, x64. It runs the
same Rust core as the other apps through the `ffi` crate, with C# bindings from
[uniffi-bindgen-cs](https://github.com/NordSecurity/uniffi-bindgen-cs).

## Install a test build

Test builds are portable zips on the `apps-*` prereleases: unzip `plaintext-windows-x64.zip` anywhere and run
`Plaintext.exe`. It brings its own .NET and Windows App SDK, so nothing else needs installing. The build isn't
signed yet, so SmartScreen says "Windows protected your PC": choose **More info**, then **Run anyway**.

Your data stays in `%LOCALAPPDATA%\Plaintext`: `plaintext.json` (accounts, settings, and sessions sealed with your
Windows Hello key) and `data\` (each account's encrypted copy of its vaults). Secret Keys are sealed with DPAPI, which opens them only
for your Windows user on this PC. Deleting the folder signs this PC out of every account.

## Build

On a Mac or Linux, with rustup, [zig](https://ziglang.org) and `cargo install --locked cargo-zigbuild`:

```sh
windows/build-rust.sh   # plaintext_ffi.dll and its C# bindings into windows/Generated
windows/test.sh         # the app's Core against a local server (needs the .NET 10 SDK)
```

Then, on Windows with the [.NET 10 SDK](https://dotnet.microsoft.com/download/dotnet/10.0) (no Visual Studio needed),
copy `windows/` over and run `windows\build.ps1`. It writes the app to `windows\dist\Plaintext` and the zip to
`windows\dist\plaintext-windows-x64.zip`.

## Layout

- `Core/`: everything but the windows (accounts, unlock, Windows Hello sessions, items, the generator, the Emergency
  Kit PDF). `Tests/` runs it on any OS against a real server.
- `App/`: the WinUI windows, built in code. `Platform.cs` holds the Windows parts: Windows Hello, DPAPI and the
  clipboard.

For checking the UI: `PLAINTEXT_HOME=<dir>` keeps the data elsewhere, `PLAINTEXT_THEME=light|dark` overrides Windows'
app mode, and, in a build made with `build.ps1 -Screenshots` (never one to ship), `PLAINTEXT_SCREENSHOTS=<dir>` makes a file `shot.txt` appearing there save the window as the PNG it
names (XAML draws it, so it works where screen capture of WinUI windows comes out black).
