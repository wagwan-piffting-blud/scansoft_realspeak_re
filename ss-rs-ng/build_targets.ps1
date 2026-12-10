# Build ss-rs-ng for every shipping target and collect the results into dist/.
# The steps are shared by every engine and live in
# ttsbuild/build_targets.common.ps1 (a submodule), which explains each option.
#
#     pwsh -File build_targets.ps1
#     pwsh -File build_targets.ps1 -Bake none     no Tom built in
#     pwsh -File build_targets.ps1 -Only linux-arm64
#     pwsh -File build_targets.ps1 -NoMac
#     pwsh -File build_targets.ps1 -Dist /mnt/d/drop
#     pwsh -File build_targets.ps1 -Check
#     pwsh -File build_targets.ps1 -NoBuild -Check   check dist/ as it is
#
# -Only takes macos-universal, windows-amd64, windows-x86, linux-amd64,
# linux-x86, linux-arm64, linux-armv7 or linux-armv6.

param(
    [string]$Only = "",
    [string]$Bake = "",
    [string]$Dist = "dist",
    [string]$MacHost = "wags@192.168.1.86",
    [string]$MacPath = "",
    [switch]$NoMac,
    [switch]$Check,
    [switch]$NoBuild,
    [switch]$NoDist
)

$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot
# .NET calls ([System.IO.File] etc.) resolve relative paths against the
# process's directory, which Set-Location leaves where the shell started
[Environment]::CurrentDirectory = $PSScriptRoot
$Root = $PSScriptRoot

# ---- per-app -----------------------------------------------------------------

$Bin = "ss-rs-ng"
$CrateDir = "."
$Select = @("-p", "ss-rs-ng")
if (-not $MacPath) { $MacPath = "/Users/wags/mnt/wags-desktop-documents/ssrs_re/ss-rs-ng" }
# An ELF carries its debug info inline, where a PE leaves it in a .pdb, so the
# workspace's `strip = false` costs tens of MB on every Linux binary.
# `debuginfo` rather than `symbols`: a fault still names `f_XXXXXXXX_at`.
$Flags = @{ all = @(); windows = @(); linux = @("-Cstrip=debuginfo") }

# Both Toms are built in: crates/ss-rs-ng-voice bakes, from speech/rs and
# speech/ss in the repo, the files xlate/<pack>_tom_files.txt lists. -Bake (or
# $env:SSRSNG_BAKE) takes voices: rs:isabel,rs:paulina,ss, rs:* for every
# RealSpeak voice; -Bake none bakes nothing, and such a binary needs --speech.
#
# The 32-bit targets (windows-x86, linux-x86, linux-armv7, linux-armv6) run
# the guest through a page table rather than a 4 GB window (see
# crates/ss-rs-ng-xrt/src/mem.rs). Byte-identical, somewhat slower.
function Invoke-AppPre {
    if ($Bake) { $env:SSRSNG_BAKE = $Bake }
    $packs = if ($env:SSRSNG_BAKE) { $env:SSRSNG_BAKE } else { "rs,ss" }
    # build_macos.sh reads this from the share, so the Mac bakes the same.
    [System.IO.File]::WriteAllText((Join-Path $Root ".ssrsng_bake"), $packs)
    if ($packs -eq "none") {
        Write-Host "voice: not built in - binaries will need --speech" -ForegroundColor Yellow
    } else {
        Write-Host "voice: built in for $packs" -ForegroundColor DarkGray
    }
}

function Get-AppArtifact($x, [string]$p) { return $p }

# Every run renders each phrase (or only those listed in p) from both Toms on
# disk (speech/, a --speech folder like an install's) and, unless -Bake none,
# one from the built-in RealSpeak, whose SHA256 is the same as rs-p1's. {in}
# and {out} are the phrase and output files; {rs} and {ss} are converted for
# Wine and the Mac. Phrases are written as raw ASCII bytes.
$CheckPhrases = @(
    "The National Weather Service in Norman has issued a severe thunderstorm warning for Cleveland County until 5:45 PM CDT.",
    "On 10/07/2026 the total was `$1,234.56; call 1-800-555-0199 or write to wx@example.gov.",
    "Is this the right road? Yes -- turn left at the third light, then go 2.5 miles north."
)
$CheckPaths = @{
    rs = Join-Path $PSScriptRoot "speech/rs"
    ss = Join-Path $PSScriptRoot "speech/ss"
}
$CheckRuns = @(
    @{ k = "rs"; a = @("-q", "--speech", "{rs}", "-o", "{out}", "-f", "{in}") },
    @{ k = "ss"; a = @("-q", "--speech", "{ss}", "-o", "{out}", "-f", "{in}") },
    @{ k = "raw"; p = @(0); a = @("-q", "--speech", "{rs}", "--raw", "-o", "{out}", "-f", "{in}") }
)
if ($Bake -ne "none" -and $env:SSRSNG_BAKE -ne "none") {
    $CheckRuns += @{ k = "built-in"; p = @(1); a = @("-q", "--version", "realspeak", "-o", "{out}", "-f", "{in}") }
}

# ---- end per-app -------------------------------------------------------------

. (Join-Path $PSScriptRoot "ttsbuild/build_targets.common.ps1")
