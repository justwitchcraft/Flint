# Builds the installer and the zip file: build.ps1 x64|arm64. They end up in dist/.
param([Parameter(Mandatory)][ValidateSet("x64", "arm64")][string]$Arch)
$ErrorActionPreference = "Stop"
$PSNativeCommandUseErrorActionPreference = $true
Set-Location "$PSScriptRoot/../.."
$target = @{ x64 = "x86_64-pc-windows-msvc"; arm64 = "aarch64-pc-windows-msvc" }[$Arch]
$version = (cargo metadata --no-deps --format-version 1 | ConvertFrom-Json).packages[0].version
# Nothing else has to be installed for it to run.
$env:RUSTFLAGS = "-C target-feature=+crt-static"
cargo build --release --locked --target $target

$name = "Flint-$version-windows-$Arch"
$dir = "dist/$name"
Remove-Item -Recurse -Force $dir -ErrorAction Ignore
New-Item -ItemType Directory -Force "$dir/licenses" | Out-Null
Copy-Item "target/$target/release/flint.exe", README.md, CHANGELOG.md $dir
Copy-Item assets/fonts/*LICENSE*, assets/fonts/*OFL* "$dir/licenses"
rustc --edition 2024 -O -C strip=symbols -C target-feature=+crt-static --target $target `
    packaging/windows/console.rs -o "$dir/flint.com"

Compress-Archive -Force $dir "dist/$name.zip"
$inno = "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe"
& $inno /Qp "/DVersion=$version" "/DArch=$Arch" "/DFiles=$PWD\dist\$name" "/O$PWD\dist" packaging/windows/flint.iss
