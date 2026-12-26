[CmdletBinding()]
param([switch]$Offline)
$ErrorActionPreference = "Stop"
Push-Location $PSScriptRoot
try {
    # Optionally use a local, isolated toolchain alongside the checkout.
    $local = Join-Path $PSScriptRoot "..\.toolchain"
    if (!(Get-Command cargo.exe -ErrorAction SilentlyContinue) -and
        (Test-Path -LiteralPath "$local\cargo\bin\cargo.exe")) {
        $local = (Resolve-Path $local).Path
        $env:RUSTUP_HOME = "$local\rustup"
        $env:CARGO_HOME = "$local\cache"
        $env:PATH = "$local\cargo\bin;$env:PATH"
    }
    $hostLine = rustc -vV | Select-String '^host: '
    $triple = ($hostLine.Line -replace '^host: ', '').Trim()
    if ($triple -notin "x86_64-pc-windows-msvc","x86_64-pc-windows-gnu") {
        throw "Use x64 Windows Rust (MSVC or GNU)."
    }
    if ($triple -eq "x86_64-pc-windows-gnu") {
        $tools = Join-Path (rustc --print sysroot) "lib\rustlib\$triple\bin"
        $env:PATH = "$tools;$env:PATH"
        if (!(Get-Command dlltool.exe -ErrorAction SilentlyContinue)) {
            if (!(Test-Path "$tools\llvm-ar.exe")) { throw "Install MinGW binutils or run rustup component add llvm-tools-preview" }
            $bin = New-Item -ItemType Directory -Path "target\llvm-tools" -Force
            Copy-Item "$tools\llvm-ar.exe" "$bin\dlltool.exe"
            $env:PATH = "$bin;$env:PATH"
        }
    }
    $flags = @("--locked", "--target-dir", "target")
    if ($Offline) { $flags += "--offline" }
    cargo test @flags
    if ($LASTEXITCODE) { throw "Tests failed" }
    cargo build --release @flags
    if ($LASTEXITCODE) { throw "Build failed" }
    $out = New-Item -ItemType Directory "target\BRMM-Windows-x64" -Force
    Copy-Item "target\release\brmm.exe" "$out\BRMM.exe" -Force
    Copy-Item "LICENSE","README.md" $out -Force
    $items = @("$out\BRMM.exe", "$out\LICENSE", "$out\README.md")
    if ($triple -eq "x86_64-pc-windows-gnu") {
        $loader = Get-ChildItem "target\release\build" -Recurse -Filter WebView2Loader.dll |
            Where-Object { $_.Directory.Name -eq "x64" } |
            Sort-Object LastWriteTime -Descending | Select-Object -First 1
        if (!$loader) { throw "WebView2Loader.dll missing" }
        Copy-Item -LiteralPath $loader.FullName -Destination $out -Force
        $items += "$out\WebView2Loader.dll"
    }
    Compress-Archive -LiteralPath $items -DestinationPath "target\BRMM-Windows-x64.zip" -Force
    Get-Item "target\BRMM-Windows-x64.zip"
} finally { Pop-Location }
