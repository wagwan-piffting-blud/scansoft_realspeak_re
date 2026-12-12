# Build the ss-rs-ng GUI for every shipping target and collect the installers
# into one folder.
#
#     pwsh -File build_targets.ps1
#     pwsh -File build_targets.ps1 -Only linux-arm64
#     pwsh -File build_targets.ps1 -Flavor voiceless
#     pwsh -File build_targets.ps1 -Flavor both -Dist /mnt/d/drop
#     pwsh -File build_targets.ps1 -Arm64Host ""   # arm64 here: native on arm64, else qemu (slow)
#
# -Flavor full builds both Toms in from ../speech, as the CLI does; voiceless
# (SSRSNG_BAKE=none) carries no voice files, and the app finds them in a
# folder the user picks, a RealSpeak Solo v4 or NextUp ScanSoft install, or
# $SSRSNG_SPEECH. Voiceless installers are named ss-rs-ng-voiceless_*, so
# both flavors can share a dist folder.
#
# Unlike the CLI, the GUI cannot be cross-built: Tauri links each platform's
# own webview (WebView2, webkitgtk, WKWebView). So each target builds where
# that webview lives:
#
#   windows-amd64    a Windows host, cargo tauri build     NSIS setup .exe + .msi + portable .exe
#   windows-x86      a Windows host, the same, i686        NSIS setup .exe + .msi + portable .exe
#   linux-amd64      this host's Docker, linux/Dockerfile  .deb + .AppImage
#   linux-arm64      the Pi 5's Docker over ssh://         .deb + .AppImage
#   macos-universal  the Mac over ssh, build_macos.sh      signed, notarized .dmg
#
# The Windows targets are skipped anywhere but Windows (WiX, for the .msi,
# runs only there); CI builds them on a Windows runner (ttsbuild's
# engine.yml), as it builds each of the others on a runner of its own. The
# portable .exe is the app itself, which needs nothing beside it but the
# WebView2 runtime Windows 10 and 11 carry.
#
# The Linux builds send ss-rs-ng as context (minus its build output, notes and
# oracle; speech/ included) and bring the bundles back with --output, so
# nothing has to be synced to the Pi. The Mac sees this folder over NFS and
# writes its .dmg straight into gui/dist; it asks for the login keychain
# password (codesign needs it unlocked).

param(
    [string]$Only = "",
    [ValidateSet("full", "voiceless", "both")]
    [string]$Flavor = "full",
    [string]$Dist = "",
    [switch]$NoDist,
    [string]$Arm64Host = "wags@192.168.1.250",
    [string]$MacHost = "wags@192.168.1.86",
    [string]$MacGui = "/Users/wags/mnt/wags-desktop-documents/ssrs_re/ss-rs-ng/gui"
)

$ErrorActionPreference = "Stop"
$gui = $PSScriptRoot
$root = Split-Path $gui -Parent
# the release version CI hands the build (ttsbuild/calver/SPEC.md)
. (Join-Path $root "ttsbuild/calver/gui.ps1")
$guiDist = Join-Path $gui "dist"
if (-not $Dist) { $Dist = $guiDist }
if (-not (Test-Path $Dist)) { New-Item -ItemType Directory -Path $Dist | Out-Null }
$distFull = (Resolve-Path $Dist).Path
$onArm64 = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture -eq "Arm64"

$flavors = if ($Flavor -eq "both") { @("full", "voiceless") } else { @($Flavor) }

$targets = @(
    @{ n = "windows-amd64";   note = "Windows 10/11 x64 (WebView2)" },
    @{ n = "windows-x86";     note = "Windows 10/11 32-bit (WebView2)" },
    @{ n = "linux-amd64";     note = "64-bit Linux PC, glibc 2.35+" },
    @{ n = "linux-arm64";     note = "Raspberry Pi 4/5, 64-bit OS, glibc 2.35+" },
    @{ n = "macos-universal"; note = "Apple silicon + Intel, macOS 11+" }
)

# Tauri names every bundle ss-rs-ng_<version>_...; a voiceless one becomes
# ss-rs-ng-voiceless_<version>_... on the way into dist.
function Collect($files) {
    foreach ($f in $files) {
        $name = $f.Name
        if ($script:fl -eq "voiceless" -and $name -like "ss-rs-ng_*") {
            $name = "ss-rs-ng-voiceless_" + $name.Substring(9)
        }
        $shown = $name
        if ($NoDist) {
            $shown = $f.FullName
        } else {
            Copy-Item $f.FullName (Join-Path $distFull $name) -Force
        }
        $script:built += [pscustomobject]@{
            Target = $script:cur; Flavor = $script:fl; Name = $shown; MB = [math]::Round($f.Length / 1MB)
        }
    }
}

function Build-Linux($arch, $dockerHost) {
    $tmp = Join-Path ([System.IO.Path]::GetTempPath()) "ss-rs-ng-gui-$arch-$([guid]::NewGuid().ToString('N'))"
    $argv = @()
    if ($dockerHost) { $argv += @("-H", "ssh://$dockerHost") }
    $argv += @("build", "--platform", "linux/$arch", "--build-arg", "FLAVOR=$script:fl")
    # CI's sccache-action exports these; the Dockerfile then compiles through sccache
    if ($env:ACTIONS_RUNTIME_TOKEN -and $env:ACTIONS_RESULTS_URL) {
        $argv += @("--secret", "id=gha_token,env=ACTIONS_RUNTIME_TOKEN", "--secret", "id=gha_url,env=ACTIONS_RESULTS_URL")
    }
    $argv += Get-DockerVersionArgs
    $argv += @("-f", (Join-Path $gui "linux/Dockerfile"),
               "--output", "type=local,dest=$tmp", $root)
    & docker @argv
    if ($LASTEXITCODE -ne 0) { throw "docker build for linux/$arch ($script:fl) failed" }
    Collect (Get-ChildItem $tmp -File)
    # with -NoDist the bundles stay where Collect lists them
    if (-not $NoDist) { Remove-Item $tmp -Recurse -Force }
}

# $triple is empty for the host's own (x64); $arch is Tauri's name for it in
# the installers' names, which the portable .exe follows.
function Build-Windows([string]$triple, [string]$arch) {
    $n = $script:cur
    if (-not $IsWindows) {
        if ($Only) { throw "$n builds only on Windows; CI's Windows runner builds it" }
        Write-Host "  skipped: builds only on Windows; CI's Windows runner builds it" -ForegroundColor Yellow
        return
    }
    $out = if ($triple) { Join-Path $gui "target/$triple/release" } else { Join-Path $gui "target/release" }
    $bundle = Join-Path $out "bundle"
    # stale installers of the other flavor must not be collected
    if (Test-Path $bundle) { Remove-Item $bundle -Recurse -Force }
    $env:SSRSNG_BAKE = if ($script:fl -eq "full") { "rs,ss" } else { "none" }
    $argv = @("tauri", "build", "--bundles", "nsis,msi") + (Get-TauriVersionArgs)
    # a voiceless copy updates from the voiceless installers
    if ($script:fl -eq "voiceless") { $argv += @("--config", "tauri.voiceless.json") }
    if ($triple) {
        if ((& rustup target list --installed) -notcontains $triple) {
            & rustup target add $triple
            if ($LASTEXITCODE -ne 0) { throw "rustup target add $triple failed" }
        }
        $argv += @("--target", $triple)
    }
    $exe = Join-Path $out "ss-rs-ng-gui.exe"
    # SAPI 5 voices: the engine DLLs and their .ini, which
    # tauri.windows.conf.json ships in <install dir>\sapi\ and its installer
    # hooks register. An x64 install serves 32-bit programs too.
    $sapiArch = if ($arch -eq "x64") { @("x64", "x86") } else { @("x86") }
    & (Join-Path $root "ttsbuild/ttsvoice/sapi/build.ps1") -Out (Join-Path $gui "target/ttsvoice-sapi") `
        -Helper "ss-rs-ng-gui.exe" -Arch $sapiArch -TargetDir (Join-Path $gui "target/ttsvoice-sapi-build")
    Push-Location $gui
    try {
        & cargo @argv
        if ($LASTEXITCODE -ne 0) { throw "$n ($($script:fl)) failed" }
        # the renderer is the same executable started with --render
        if ($script:fl -eq "full") {
            $chars = ("Testing one two three." | & $exe --render realspeak Tom 100 50 | Measure-Object -Character).Characters
            if ($LASTEXITCODE -ne 0 -or $chars -lt 1000) { throw "${n}: the built app does not render" }
        }
        # Start-Process, not &: outside a pipeline PowerShell closes a GUI
        # program's output pipe ("The pipe is being closed", os error 232)
        $json = Join-Path ([System.IO.Path]::GetTempPath()) "ss-rs-ng-gui-voices.json"
        $p = Start-Process $exe -ArgumentList "--ttsvoice", "voices" -NoNewWindow -Wait -PassThru -RedirectStandardOutput $json
        $doc = Get-Content $json -Raw | ConvertFrom-Json
        Remove-Item $json
        if ($p.ExitCode -ne 0 -or $doc.engine -ne "ss-rs-ng") { throw "${n}: the built app does not answer --ttsvoice" }
    } finally {
        Pop-Location
    }
    $version = (Get-Content (Join-Path $gui "tauri.conf.json") -Raw | ConvertFrom-Json).version
    $portable = Join-Path $bundle "portable/ss-rs-ng_$($version)_$arch-portable.exe"
    New-Item -ItemType Directory -Force -Path (Split-Path $portable -Parent) | Out-Null
    Copy-Item $exe $portable -Force
    Reset-BundleType $portable
    $files = @(Get-ChildItem (Join-Path $bundle "nsis") -Filter "*.exe") +
             @(Get-ChildItem (Join-Path $bundle "msi") -Filter "*.msi") +
             @(Get-Item $portable)
    Collect $files
}

$built = @()
foreach ($x in $targets) {
    if ($Only -and $x.n -ne $Only) { continue }
    foreach ($fl in $flavors) {
        $cur = $x.n
        Write-Host ""
        Write-Host "=== $($x.n), $fl " -NoNewline
        Write-Host "($($x.note))" -ForegroundColor DarkGray

        switch ($x.n) {
            "windows-amd64" {
                Build-Windows "" "x64"
            }
            "windows-x86" {
                Build-Windows "i686-pc-windows-msvc" "x86"
            }
            "linux-amd64" {
                Build-Linux "amd64" ""
            }
            "linux-arm64" {
                if (-not $Arm64Host -and -not $onArm64) {
                    Write-Host "  no -Arm64Host: building under qemu on this host's Docker, expect hours" -ForegroundColor Yellow
                }
                Build-Linux "arm64" $Arm64Host
            }
            "macos-universal" {
                $envs = if ($fl -eq "voiceless") { "VOICELESS=1 " } else { "" }
                # Start-Process gives ssh this terminal outright, so the
                # keychain prompt always shows.
                $ssh = Start-Process ssh -NoNewWindow -Wait -PassThru -ArgumentList @("-t", $MacHost,
                    "`"security unlock-keychain ~/Library/Keychains/login.keychain-db && cd '$MacGui' && $($envs)bash build_macos.sh`"")
                if ($ssh.ExitCode -ne 0) { throw "macos-universal ($fl) failed" }
                # build_macos.sh names it itself and writes it into gui/dist over NFS
                $prefix = if ($fl -eq "voiceless") { "ss-rs-ng-voiceless_" } else { "ss-rs-ng_" }
                $dmg = Get-ChildItem $guiDist -Filter "$($prefix)*_universal.dmg" |
                    Sort-Object LastWriteTime | Select-Object -Last 1
                if ($guiDist -ne $distFull -and -not $NoDist) {
                    Copy-Item $dmg.FullName (Join-Path $distFull $dmg.Name) -Force
                }
                $built += [pscustomobject]@{
                    Target = $cur; Flavor = $fl; Name = $dmg.Name; MB = [math]::Round($dmg.Length / 1MB)
                }
            }
        }
    }
}

Write-Host ""
$built | Format-Table Target, Flavor, Name, MB -AutoSize
if (-not $NoDist) { Write-Host "collected into $distFull" -ForegroundColor Green }
