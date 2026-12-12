<#
.SYNOPSIS
Boots nova-boot in QEMU in a set of scenarios and checks the serial log.

.DESCRIPTION
Builds nova-boot, fake-os and probe for x86_64-unknown-uefi (nova-boot also as the
release build people install, which some scenarios boot; and nova-render-cli for
the host, for the golden screenshots), then for each scenario
makes a fresh ESP folder under tests\out\esp\<scenario> with nova-boot.efi at
\EFI\BOOT\BOOTX64.EFI and \EFI\nova-boot\nova-boot.efi, runs
run-qemu.ps1 on it and checks the log. Prints PASS/FAIL per scenario and exits
with 1 if any failed. -Only runs the named scenarios.

Runs on Windows PowerShell 5.1 and PowerShell 7.

.EXAMPLE
.\tests\vm-tests.ps1
.\tests\vm-tests.ps1 -Only efi_entry_boots,nothing_found
#>
param([string[]]$Only = @())

$ErrorActionPreference = "Stop"

$root = Split-Path $PSScriptRoot -Parent
$runQemu = Join-Path $PSScriptRoot "run-qemu.ps1"
$efiDir = Join-Path $root "target\x86_64-unknown-uefi\debug"
$releaseDir = Join-Path $root "target\x86_64-unknown-uefi\release"
$espRoot = Join-Path $PSScriptRoot "out\esp"
$Only = @($Only | ForEach-Object { $_ -split "," } | Where-Object { $_ -ne "" })

# --- build -------------------------------------------------------------------

$cargo = Join-Path $env:USERPROFILE ".cargo\bin\cargo.exe"
if (-not (Test-Path $cargo)) { $cargo = "cargo" }
Push-Location $root
try {
    # cargo writes progress to stderr; keep it from turning into an error record.
    $ErrorActionPreference = "Continue"
    & $cargo build -p nova-boot -p fake-os -p probe --target x86_64-unknown-uefi 2>&1 |
        ForEach-Object { "$_" } | Write-Host
    $buildOk = ($LASTEXITCODE -eq 0)
    & $cargo build -p nova-boot --release --target x86_64-unknown-uefi 2>&1 |
        ForEach-Object { "$_" } | Write-Host
    $buildOk = $buildOk -and ($LASTEXITCODE -eq 0)
    & $cargo build -p nova-render-cli 2>&1 | ForEach-Object { "$_" } | Write-Host
    $buildOk = $buildOk -and ($LASTEXITCODE -eq 0)
    $ErrorActionPreference = "Stop"
} finally {
    Pop-Location
}
if (-not $buildOk) { Write-Host "BUILD FAILED (scenarios will fail)" -ForegroundColor Red }

# --- helpers -----------------------------------------------------------------

function New-Esp([string]$name, [bool]$release = $false) {
    $esp = Join-Path $espRoot $name
    if (Test-Path $esp) { Remove-Item $esp -Recurse -Force }
    New-Item -ItemType Directory -Force (Join-Path $esp "EFI\BOOT") | Out-Null
    New-Item -ItemType Directory -Force (Join-Path $esp "EFI\nova-boot") | Out-Null
    $boot = Join-Path $(if ($release) { $releaseDir } else { $efiDir }) "nova-boot.efi"
    if (-not (Test-Path $boot)) { throw "nova-boot.efi was not built" }
    Copy-Item $boot (Join-Path $esp "EFI\BOOT\BOOTX64.EFI")
    Copy-Item $boot (Join-Path $esp "EFI\nova-boot\nova-boot.efi")
    return $esp
}

function Add-File([string]$esp, [string]$relPath, $content) {
    $path = Join-Path $esp $relPath
    New-Item -ItemType Directory -Force (Split-Path $path -Parent) | Out-Null
    if ($content -is [byte[]]) {
        [System.IO.File]::WriteAllBytes($path, $content)
    } elseif ($content -is [array]) {
        throw "Add-File: content for $relPath must be a string or [byte[]]"
    } else {
        [System.IO.File]::WriteAllText($path, [string]$content)  # UTF-8, no BOM
    }
}

function Add-FakeOs([string]$esp, [string]$relPath) {
    $path = Join-Path $esp $relPath
    New-Item -ItemType Directory -Force (Split-Path $path -Parent) | Out-Null
    Copy-Item (Join-Path $efiDir "fake-os.efi") $path
}

function Add-Config([string]$esp, $content) {
    Add-File $esp "EFI\nova-boot\boot.conf" $content
}

# The Alpine netboot kernel and initramfs (git-ignored, see tests\assets).
$assets = Join-Path $PSScriptRoot "assets"
function Add-Asset([string]$dir, [string]$asset, [string]$relPath) {
    $src = Join-Path $assets $asset
    if (-not (Test-Path $src)) { throw "Missing test asset: $src" }
    $path = Join-Path $dir $relPath
    New-Item -ItemType Directory -Force (Split-Path $path -Parent) | Out-Null
    Copy-Item $src $path
}

# An extra, empty FAT volume for the current scenario, attached after the boot one.
function New-Volume([string]$suffix) {
    $dir = Join-Path $espRoot "$($script:scenario)-$suffix"
    if (Test-Path $dir) { Remove-Item $dir -Recurse -Force }
    New-Item -ItemType Directory -Force $dir | Out-Null
    $script:extraVolumes += $dir
    return $dir
}

# Each check is @(description, scriptblock taking the log text).
function Has([string]$text) { return @("contains '$text'", { param($l) $l.Contains($text) }.GetNewClosure()) }
function Lacks([string]$text) { return @("does not contain '$text'", { param($l) -not $l.Contains($text) }.GetNewClosure()) }
function Before([string]$first, [string]$then) {
    return @("'$first' then later '$then'", {
            param($l)
            $i = $l.IndexOf($first)
            $i -ge 0 -and $l.IndexOf($then, $i + $first.Length) -ge 0
        }.GetNewClosure())
}
function Matches([string]$pattern) {
    return @("matches /$pattern/", { param($l) $l -match $pattern }.GetNewClosure())
}
function Either([string]$a, [string]$b) {
    return @("contains '$a' or '$b'", { param($l) $l.Contains($a) -or $l.Contains($b) }.GetNewClosure())
}
# A check that runs `$test` (taking the log) at script scope, so it can use the
# helper functions below.
function Check([string]$description, [scriptblock]$test) { return @($description, $test) }
$timedOut = Has "[run-qemu] TIMEOUT"
$stepsRan = Lacks "[run-qemu] STEPS STOPPED"
$exitedItself = Lacks "[run-qemu] TIMEOUT"

$results = @()
# `$release` boots the release build of nova-boot instead of the debug one.
function Invoke-Scenario([string]$name, [scriptblock]$setup, [hashtable]$qemu, [object[]]$checks, [bool]$release = $false) {
    if ($Only.Count -gt 0 -and $Only -notcontains $name) { return }
    Write-Host "--- $name"
    $failures = @()
    try {
        $script:scenario = $name
        $script:extraVolumes = @()
        $esp = New-Esp $name $release
        & $setup $esp | Out-Null
        $log = & $runQemu -Esp (@($esp) + $script:extraVolumes) -Name "vm-$name" @qemu
        foreach ($check in $checks) {
            if (-not (& $check[1] $log)) { $failures += "log $($check[0])" }
        }
    } catch {
        $failures += "error: $_"
    }
    if ($failures.Count -eq 0) {
        Write-Host "PASS $name" -ForegroundColor Green
    } else {
        Write-Host "FAIL $name" -ForegroundColor Red
        $failures | ForEach-Object { Write-Host "     $_" }
        Write-Host "     (log: tests\out\vm-$name.log)"
    }
    $script:results += [pscustomobject]@{ Name = $name; Passed = ($failures.Count -eq 0) }
}

# --- scenarios ---------------------------------------------------------------

Invoke-Scenario "efi_entry_boots" {
    param($esp)
    Add-FakeOs $esp "EFI\tools\fake.efi"
    Add-Config $esp "timeout = 1`r`n[entry]`r`ntitle = Fake tool`r`nkind = efi`r`npath = EFI/tools/fake.efi`r`noptions = hello`r`n"
} @{ TimeoutSec = 60 } @(
    (Has "Fake tool"), (Has "FAKE-OS STARTED: hello"), $exitedItself
)

Invoke-Scenario "auto_windows" {
    param($esp)
    Add-FakeOs $esp "EFI\Microsoft\Boot\bootmgfw.efi"
} @{ TimeoutSec = 60; Keys = @("ret"); WaitFor = "Windows Boot Manager" } @(
    (Has "No boot.conf found"), (Has "FAKE-OS STARTED"), $exitedItself
)

# Windows is listed first but is not a valid EFI file, so only moving down to
# "Boot GRUB" starts fake-os.
Invoke-Scenario "grub_entry" {
    param($esp)
    Add-File $esp "EFI\Microsoft\Boot\bootmgfw.efi" "not an EFI application"
    Add-FakeOs $esp "EFI\cachyos\grubx64.efi"
} @{ TimeoutSec = 60; Keys = @("down", "ret"); WaitFor = "Boot GRUB" } @(
    (Has "Windows Boot Manager"), (Has "FAKE-OS STARTED"), $exitedItself
)

Invoke-Scenario "missing_file_returns_to_menu" {
    param($esp)
    Add-Config $esp "timeout = 0`r`n[entry]`r`ntitle = Ghost`r`nkind = efi`r`npath = EFI/nowhere/ghost.efi`r`n"
} @{ TimeoutSec = 20; Keys = @("spc"); WaitFor = "Press any key" } @(
    (Has "File not found: \EFI\nowhere\ghost.efi"),
    (Before "File not found" "Ghost"), (Before "File not found" "Reboot"),
    (Lacks "FAKE-OS"), $timedOut
)

# fake-os returns when its options contain "exit", after switching to its widest
# text mode. nova-boot says so, resets the console (back to mode 0, 80
# columns, so the long notice is cut at 79) and shows the menu again.
Invoke-Scenario "app_exit_returns_to_menu" {
    param($esp)
    Add-FakeOs $esp "EFI\tools\fake.efi"
    Add-Config $esp ("timeout = 0`r`n[" + ("x" * 200) + "`r`n[entry]`r`ntitle = Fake tool`r`nkind = efi`r`npath = EFI/tools/fake.efi`r`noptions = exit`r`n")
} @{ TimeoutSec = 25; Keys = @("spc"); WaitFor = "Press any key" } @(
    (Has "FAKE-OS STARTED: exit"), (Has "Fake tool exited"),
    (Before "Fake tool exited" "> Fake tool"), (Before "Fake tool exited" "Firmware settings"),
    (Before "Fake tool exited" "Reboot"),
    (Has ("line 2: unknown section [" + "x" * 51 + "...")), (Lacks ("x" * 60)),
    $timedOut
)

# 20 bad lines: only 5 notices and a count are drawn, each cut to the screen
# width, so the entries stay on an 80x25 screen.
Invoke-Scenario "bad_config_still_menu" {
    param($esp)
    $text = "timeout = -1`r`n[" + ("x" * 200) + "`r`nthis is { not a config`r`n"
    for ($i = 0; $i -lt 18; $i++) { $text += "bogus $i`r`n" }
    Add-Config $esp ($text + "[entry]`r`ntitle = Fake tool`r`nkind = efi`r`npath = EFI/tools/fake.efi`r`n")
} @{ TimeoutSec = 15 } @(
    (Has "line 2: unknown section [xxx"), (Lacks ("x" * 120)),
    (Has "line 6:"), (Lacks "line 7:"), (Has "... and 15 more problems in boot.conf"),
    (Before "more problems" "Fake tool"), (Before "more problems" "Firmware settings"),
    (Before "more problems" "Reboot"), $timedOut
)

Invoke-Scenario "nothing_found" { param($esp) } @{ TimeoutSec = 15 } @(
    (Has "No boot.conf found"), (Has "Firmware settings"), (Has "Reboot"), $timedOut
)

Invoke-Scenario "keys_stop_countdown" {
    param($esp)
    Add-FakeOs $esp "EFI\tools\fake.efi"
    Add-Config $esp "timeout = 2`r`n[entry]`r`ntitle = Fake tool`r`nkind = efi`r`npath = EFI/tools/fake.efi`r`n"
} @{ TimeoutSec = 14; Keys = @("down"); WaitFor = "Fake tool" } @(
    (Has "Fake tool"), (Lacks "FAKE-OS"), $timedOut
)

# A non-boot default must never run on its own (no reboot loop).
Invoke-Scenario "default_reboot_no_loop" {
    param($esp)
    Add-FakeOs $esp "EFI\tools\fake.efi"
    Add-Config $esp "timeout = 0`r`ndefault = Reboot`r`n[entry]`r`ntitle = Fake tool`r`nkind = efi`r`npath = EFI/tools/fake.efi`r`n"
} @{ TimeoutSec = 15 } @(
    (Has "Fake tool"), (Has "> Reboot"), (Lacks "FAKE-OS"), $timedOut
)

# boot.conf saved by Notepad as "Unicode" (UTF-16 LE with BOM).
Invoke-Scenario "utf16_config" {
    param($esp)
    Add-FakeOs $esp "EFI\tools\fake.efi"
    $text = "timeout = 0`r`n[entry]`r`ntitle = Fake tool`r`nkind = efi`r`npath = EFI/tools/fake.efi`r`noptions = from-utf16`r`n"
    Add-Config $esp ([byte[]]((0xFF, 0xFE) + [System.Text.Encoding]::Unicode.GetBytes($text)))
} @{ TimeoutSec = 60 } @(
    (Has "FAKE-OS STARTED: from-utf16"), $exitedItself
)

Invoke-Scenario "unreadable_config" {
    param($esp)
    Add-Config $esp ([byte[]](0x74, 0x69, 0x6D, 0xE9, 0xFF, 0x0D, 0x0A))
} @{ TimeoutSec = 15 } @(
    (Has "boot.conf could not be read"), (Has "Reboot"), $timedOut
)

$kernels = "EFI\nova-boot\kernels"
function Get-LinuxConfig([int]$initrds) {
    $text = "timeout = 0`r`n[entry]`r`ntitle = Alpine`r`nkind = linux`r`nkernel = EFI/nova-boot/kernels/vmlinuz-virt`r`n"
    for ($i = 0; $i -lt $initrds; $i++) { $text += "initrd = EFI/nova-boot/kernels/initramfs-virt`r`n" }
    # no_timer_check: under TCG on a busy host the kernel's IO-APIC timer
    # check can fail and panic before the initramfs markers.
    return $text + "options = console=ttyS0 nova_boot_test=42 no_timer_check`r`n"
}
# The kernel ends in an emergency shell (no boot media); these markers come first.
$linuxStarted = @(
    (Has "Linux version"), (Has "nova_boot_test=42"),
    (Either "Unpacking initramfs" "Freeing initrd memory")
)

Invoke-Scenario "linux_boots" {
    param($esp)
    Add-Asset $esp "vmlinuz-virt" "$kernels\vmlinuz-virt"
    Add-Asset $esp "initramfs-virt" "$kernels\initramfs-virt"
    Add-Config $esp (Get-LinuxConfig 1)
} @{ TimeoutSec = 30 } $linuxStarted

# Two `initrd =` lines become two `initrd=` arguments; the kernel still starts.
Invoke-Scenario "two_initrds" {
    param($esp)
    Add-Asset $esp "vmlinuz-virt" "$kernels\vmlinuz-virt"
    Add-Asset $esp "initramfs-virt" "$kernels\initramfs-virt"
    Add-Config $esp (Get-LinuxConfig 2)
} @{ TimeoutSec = 30 } ($linuxStarted + @(, (Has "initrd=\EFI\nova-boot\kernels\initramfs-virt initrd=\EFI\nova-boot\kernels\initramfs-virt console=ttyS0")))

# The EFI stub only reads initrds from the kernel's own volume.
Invoke-Scenario "initrd_other_volume_refused" {
    param($esp)
    Add-Asset $esp "vmlinuz-virt" "$kernels\vmlinuz-virt"
    Add-Asset (New-Volume "b") "initramfs-virt" "$kernels\initramfs-virt"
    Add-Config $esp (Get-LinuxConfig 1)
} @{ TimeoutSec = 20; Keys = @("spc"); WaitFor = "Press any key" } @(
    (Has "The initrd must be on the same partition as the kernel: \EFI\nova-boot\kernels\initramfs-virt"),
    (Before "same partition" "Alpine"), (Before "same partition" "Reboot"),
    (Lacks "Linux version"), $timedOut
)

Invoke-Scenario "missing_kernel_returns_to_menu" {
    param($esp)
    Add-Config $esp (Get-LinuxConfig 0)
} @{ TimeoutSec = 20; Keys = @("spc"); WaitFor = "Press any key" } @(
    (Has "File not found: \EFI\nova-boot\kernels\vmlinuz-virt"),
    (Before "File not found" "Alpine"), (Before "File not found" "Reboot"),
    (Lacks "Linux version"), $timedOut
)

# The read-only hardware probe: replaces nova-boot as the boot file. -no-reboot
# makes QEMU exit at the probe's cold reset.
Invoke-Scenario "probe_runs" {
    param($esp)
    Copy-Item (Join-Path $efiDir "probe.efi") (Join-Path $esp "EFI\BOOT\BOOTX64.EFI") -Force
} @{ TimeoutSec = 60; Keys = @("spc"); WaitFor = "Press any key to restart"
     ExtraArgs = @("-device", "qemu-xhci", "-device", "usb-mouse", "-no-reboot") } @(
    (Has "Graphics modes:"), (Matches "1600x900 offered: (yes|no)"),
    (Before "Probe summary" "Modes: "), (Matches "Modes: \d+x\d+ \d+x\d+"),
    (Matches "Simple Pointer handles: \d+"), (Matches "Absolute Pointer handles: \d+"),
    (Matches "Mouse click seen: (yes|no)"), (Has "restart"), $exitedItself
)

# --- themed menu --------------------------------------------------------------

$themes = Join-Path $PSScriptRoot "themes"
$screens = Join-Path $PSScriptRoot "out\screens"
$renderCli = Join-Path $root "target\debug\nova-render-cli.exe"
$themeDir = "EFI\nova-boot\theme"
# Serial line nova-boot writes once the first themed frame is on screen
# (at start and after each return from text mode).
$drew = "nova-boot: drew theme "

# Copies a test theme to the ESP; `$without` names files to leave out. Themes other
# than "basic" hold only their theme.json and use basic's images and font.
function Add-Theme([string]$esp, [string]$theme, [string[]]$without = @()) {
    $dest = Join-Path $esp $themeDir
    Copy-Item -Recurse (Join-Path $themes "basic") $dest
    if ($theme -ne "basic") { Copy-Item (Join-Path $themes "$theme\*") $dest -Force }
    foreach ($f in $without) { Remove-Item (Join-Path $dest $f) }
}

function Get-Screen([string]$name) { return Join-Path $screens "$name.ppm" }

# A binary PPM (as QEMU's screendump and nova-render-cli write) as width, height
# and RGB bytes from `Offset`.
function Read-Ppm([string]$file) {
    $bytes = [System.IO.File]::ReadAllBytes($file)
    $head = [System.Text.Encoding]::ASCII.GetString($bytes, 0, [Math]::Min(64, $bytes.Length))
    if ($head -notmatch '^P6\s+(\d+)\s+(\d+)\s+255\s') { throw "not a binary PPM: $file" }
    $ppm = @{ Width = [int]$Matches[1]; Height = [int]$Matches[2]; Bytes = $bytes; Offset = $Matches[0].Length }
    if ($bytes.Length -ne $ppm.Offset + 3 * $ppm.Width * $ppm.Height) { throw "PPM size mismatch: $file" }
    return $ppm
}

# Whether any pixel (sampled every 4th) between percentages x0..x1 and
# y0..y1 of the screen is not black.
function Test-NotBlack([string]$file, [double]$x0, [double]$x1, [double]$y0, [double]$y1) {
    $p = Read-Ppm $file
    for ($y = [int]($p.Height * $y0); $y -lt [int]($p.Height * $y1); $y += 4) {
        for ($x = [int]($p.Width * $x0); $x -lt [int]($p.Width * $x1); $x += 4) {
            $i = $p.Offset + 3 * ($y * $p.Width + $x)
            if ($p.Bytes[$i] -ne 0 -or $p.Bytes[$i + 1] -ne 0 -or $p.Bytes[$i + 2] -ne 0) { return $true }
        }
    }
    return $false
}

function Test-SameFile([string]$a, [string]$b) {
    return (Get-FileHash $a -Algorithm SHA256).Hash -eq (Get-FileHash $b -Algorithm SHA256).Hash
}

# Renders `$theme` with nova-render-cli at the size nova-boot reported in `$log`
# and checks that the screendump `$screen` has exactly the same pixels.
# Countdown hidden (nova-render-cli's default): the scenarios using this have no
# boot.conf, so the default entry is "Firmware settings", which never counts down.
# `$extra` are more nova-render-cli flags (for example --time 100000 for a settled animation).
function Test-Golden([string]$log, [string]$theme, [string]$screen, [string]$entries, [int]$selected, [string[]]$extra = @()) {
    if ($log -notmatch ([regex]::Escape($drew) + '(\d+)x(\d+)')) { return $false }
    # nova-render-cli reports on stderr; that must not stop the script.
    $ErrorActionPreference = "Continue"
    $expected = $screen -replace '\.ppm$', '-expected.ppm'
    & $renderCli $theme $Matches[1] $Matches[2] $expected --entries $entries --selected $selected @extra 2>&1 |
        ForEach-Object { "$_" } | Out-Null
    if ($LASTEXITCODE -ne 0) { return $false }
    if (Test-SameFile $screen $expected) { return $true }
    $got = Read-Ppm $screen
    $want = Read-Ppm $expected
    Write-Host "     screen $($got.Width)x$($got.Height), nova-render-cli $($want.Width)x$($want.Height)"
    return $false
}

$builtIns = "Firmware settings:firmware,Reboot:reboot"
# Serial lines: a frame that no longer moves shows selection N; frame times while animating.
$settled = "nova-boot: settled, selected "
$animating = "nova-boot: animating: "
$settledFlags = @("--time", "100000")

# Sets values in the ESP's theme.json: `$edit` gets the parsed theme.
function Edit-Theme([string]$esp, [scriptblock]$edit) {
    $file = Join-Path $esp "$themeDir\theme.json"
    $t = Get-Content $file -Raw | ConvertFrom-Json
    & $edit $t
    Add-File $esp "$themeDir\theme.json" ($t | ConvertTo-Json -Depth 10)
}

Invoke-Scenario "theme_draws" {
    param($esp)
    Add-Theme $esp "basic"
} @{ TimeoutSec = 120; StopAfterSteps = $true; Steps = @("wait:$drew", "dump:$(Get-Screen 'theme_draws')") } @(
    (Has "$($drew)"), (Lacks "Theme not used"), $stepsRan,
    (Check "menu area of the screen is not black" { param($l) Test-NotBlack (Get-Screen "theme_draws") 0.3 0.7 0.3 0.75 })
)

Invoke-Scenario "golden_matches" {
    param($esp)
    Add-Theme $esp "basic"
} @{ TimeoutSec = 120; StopAfterSteps = $true; Steps = @("wait:$drew", "dump:$(Get-Screen 'golden_matches')") } @(
    (Lacks "Theme not used"), $stepsRan,
    (Check "screen equals nova-render-cli" {
            param($l) Test-Golden $l (Join-Path $themes "basic") (Get-Screen "golden_matches") $builtIns 0
        })
)

# A heavy theme: a 300 px panel radius and a 120 px title. The serial line
# says how long the frame took; the screen still equals nova-render-cli.
Invoke-Scenario "heavy_theme_matches" {
    param($esp)
    Add-Theme $esp "basic"
    $file = Join-Path $esp "$themeDir\theme.json"
    $t = Get-Content $file -Raw | ConvertFrom-Json
    $t.menu.rect.x.pct = 10.0; $t.menu.rect.y.pct = 10.0
    $t.menu.rect.w.pct = 80.0; $t.menu.rect.h.pct = 85.0
    $t.menu.panel.radius = 300
    $t.title.size = 120
    Add-File $esp "$themeDir\theme.json" ($t | ConvertTo-Json -Depth 10)
} @{ TimeoutSec = 180; StopAfterSteps = $true; Steps = @("wait:$drew", "dump:$(Get-Screen 'heavy_theme')") } @(
    (Lacks "Theme not used"), $stepsRan,
    (Check "screen equals nova-render-cli" {
            param($l) Test-Golden $l (Join-Path $espRoot "heavy_theme_matches\$themeDir") (Get-Screen "heavy_theme") $builtIns 0
        })
)

Invoke-Scenario "broken_theme_json_falls_back" {
    param($esp)
    Add-Theme $esp "basic"
    Add-File $esp "$themeDir\theme.json" "{ `"version`": 1, `"menu`": "
} @{ TimeoutSec = 15 } @(
    (Has "Theme not used: theme.json is not valid"),
    (Before "Theme not used" "Firmware settings"), (Has "Reboot"), (Lacks $drew), $timedOut
)

# Files are checked for size before they are read: a huge file on the drive
# must not use up the firmware's memory (that would stop every boot). The
# theme.json here is valid, only padded past 1 MB.
Invoke-Scenario "theme_json_too_big_falls_back" {
    param($esp)
    Add-Theme $esp "basic"
    $file = Join-Path $esp "$themeDir\theme.json"
    Add-File $esp "$themeDir\theme.json" ((Get-Content $file -Raw) + (" " * (2 * 1024 * 1024)))
} @{ TimeoutSec = 20 } @(
    (Has "Theme not used: theme.json is too big: 2"), (Has "at most 1 MB allowed"),
    (Before "Theme not used" "Firmware settings"), (Has "Reboot"), (Lacks $drew), $timedOut
)

Invoke-Scenario "font_too_big_falls_back" {
    param($esp)
    Add-Theme $esp "basic"
    Add-File $esp "$themeDir\DejaVuSans.ttf" (New-Object byte[] (21 * 1024 * 1024))
} @{ TimeoutSec = 30 } @(
    (Has "Theme not used: no usable font: font file `"DejaVuSans.ttf`" is too big"),
    (Before "Theme not used" "Firmware settings"), (Lacks $drew), $timedOut
)

Invoke-Scenario "config_too_big" {
    param($esp)
    Add-Config $esp ("timeout = 0`r`n" + (" " * (2 * 1024 * 1024)))
} @{ TimeoutSec = 15 } @(
    (Has "boot.conf could not be read: too big: 2"), (Has "Reboot"), $timedOut
)

# The background image is gone: the theme is still drawn, on its fallback colour.
Invoke-Scenario "missing_background_uses_colour" {
    param($esp)
    Add-Theme $esp "basic" @("background.png")
} @{ TimeoutSec = 120; StopAfterSteps = $true; Steps = @("wait:$drew", "dump:$(Get-Screen 'missing_background')") } @(
    (Lacks "Theme not used"), (Has "background.image"), $stepsRan,
    (Check "screen equals nova-render-cli without the background" {
            param($l) Test-Golden $l (Join-Path $espRoot "missing_background_uses_colour\$themeDir") (Get-Screen "missing_background") $builtIns 0
        })
)

Invoke-Scenario "no_font_falls_back" {
    param($esp)
    Add-Theme $esp "basic" @("DejaVuSans.ttf")
} @{ TimeoutSec = 30 } @(
    (Has "Theme not used: no usable font"), (Has "DejaVuSans.ttf"),
    (Before "Theme not used" "Firmware settings"), (Has "Reboot"), (Lacks $drew), $timedOut
)

# Down changes the picture (nova-boot reports the frame with the new
# selection); Enter starts fake-os, which returns; after the error
# message the themed menu is drawn again exactly as before.
Invoke-Scenario "keys_work_themed" {
    param($esp)
    Add-Theme $esp "basic"
    Add-FakeOs $esp "EFI\tools\fake.efi"
    Add-Config $esp "timeout = -1`r`n[entry]`r`ntitle = Fake tool`r`nkind = efi`r`npath = EFI/tools/fake.efi`r`noptions = exit`r`n"
} @{ TimeoutSec = 180; StopAfterSteps = $true; Steps = @(
        "wait:$($drew)", "dump:$(Get-Screen 'keys_first')",
        "key:down", "wait:$($settled)1", "dump:$(Get-Screen 'keys_down')",
        "key:up", "key:ret", "wait:FAKE-OS STARTED: exit",
        "wait:Press any key", "key:spc", "wait:$($drew)", "dump:$(Get-Screen 'keys_back')"
    ) } @(
    (Lacks "Theme not used"), (Has "Fake tool exited"), $stepsRan,
    (Check "Down changed the screen" { param($l) -not (Test-SameFile (Get-Screen "keys_first") (Get-Screen "keys_down")) }),
    (Check "menu drawn again after the app returned" { param($l) Test-SameFile (Get-Screen "keys_first") (Get-Screen "keys_back") })
)

# The escape hatch: a key pressed while nova-boot starts skips the theme.
# QEMU cannot hold a key across the boot, so space is tapped from power-on
# until nova-boot's first output; taps before the keyboard driver starts
# are lost, the rest wait in the console's key buffer.
Invoke-Scenario "escape_hatch_skips_theme" {
    param($esp)
    Add-Theme $esp "basic"
} @{ TimeoutSec = 30; Steps = @("keyuntil:spc|nova-boot") } @(
    (Has "Theme skipped (key held at startup)"),
    (Before "Theme skipped" "Firmware settings"), (Has "Reboot"), (Has "No boot.conf found"),
    (Lacks $drew), $stepsRan, $timedOut
)

# --- animations ----------------------------------------------------------------

# Entrance, glide, icon scale and exit: the first frame is mid-entrance; once
# settled the screen equals nova-render-cli long after the start.
Invoke-Scenario "animated_settles_golden" {
    param($esp)
    Add-Theme $esp "animated"
} @{ TimeoutSec = 120; StopAfterSteps = $true; Steps = @(
        "wait:$drew", "dump:$(Get-Screen 'animated_first')", "wait:$($settled)0", "dump:$(Get-Screen 'animated_settled')") } @(
    (Lacks "Theme not used"), $stepsRan,
    (Check "the entrance was playing at first" { param($l) -not (Test-SameFile (Get-Screen "animated_first") (Get-Screen "animated_settled")) }),
    (Check "settled screen equals nova-render-cli --time 100000" {
            param($l) Test-Golden $l (Join-Path $espRoot "animated_settles_golden\$themeDir") (Get-Screen "animated_settled") $builtIns 0 $settledFlags
        })
)

# A live background keeps moving: two screens 2 s apart (a frame-time line between) differ.
Invoke-Scenario "live_background_changes" {
    param($esp)
    Add-Theme $esp "starfield"
} @{ TimeoutSec = 120; StopAfterSteps = $true; Steps = @(
        "wait:$drew", "dump:$(Get-Screen 'live_a')", "wait:$animating", "dump:$(Get-Screen 'live_b')") } @(
    (Lacks "Theme not used"), $stepsRan, (Matches "animating: \d+ frames in \d+ ms, average \d+\.\d ms per frame"),
    (Check "the background moved" { param($l) -not (Test-SameFile (Get-Screen "live_a") (Get-Screen "live_b")) })
)

# The countdown starts the entry: the exit animation plays, the entry starts and
# returns; the entrance plays again and the menu settles as nova-render-cli draws it.
Invoke-Scenario "exit_animation_starts_entry" {
    param($esp)
    Add-Theme $esp "animated"
    Add-FakeOs $esp "EFI\tools\fake.efi"
    Add-Config $esp "timeout = 2`r`n[entry]`r`ntitle = Fake tool`r`nkind = efi`r`npath = EFI/tools/fake.efi`r`noptions = exit`r`n"
} @{ TimeoutSec = 180; StopAfterSteps = $true; Steps = @(
        "wait:$drew", "wait:nova-boot: exit animation played", "wait:FAKE-OS STARTED: exit",
        "wait:Press any key", "key:spc", "wait:$drew", "wait:$($settled)0", "dump:$(Get-Screen 'exit_back')") } @(
    (Lacks "Theme not used"), $stepsRan, (Matches "exit animation played: \d+ frames in \d+ ms"),
    (Before "exit animation played" "FAKE-OS STARTED: exit"),
    (Check "menu shown again, settled, as nova-render-cli draws it" {
            param($l) Test-Golden $l (Join-Path $espRoot "exit_animation_starts_entry\$themeDir") (Get-Screen "exit_back") "Fake tool,$builtIns" 0 $settledFlags
        })
)

# A key pressed during a long exit animation skips it; the entry still starts.
Invoke-Scenario "key_skips_exit_animation" {
    param($esp)
    Add-Theme $esp "animated"
    Edit-Theme $esp { param($t) $t.animation.exit.duration_ms = 8000 }
    Add-FakeOs $esp "EFI\tools\fake.efi"
    Add-Config $esp "timeout = -1`r`n[entry]`r`ntitle = Fake tool`r`nkind = efi`r`npath = EFI/tools/fake.efi`r`n"
} @{ TimeoutSec = 120; Steps = @("wait:$($settled)0", "key:ret", "key:spc") } @(
    (Lacks "Theme not used"), $stepsRan, (Has "nova-boot: exit animation skipped"),
    (Before "exit animation skipped" "FAKE-OS STARTED"), $exitedItself
)

# Down during a long entrance: the entrance jumps to its end, the highlight
# moves, and the settled screen has the second entry selected.
Invoke-Scenario "key_during_entrance" {
    param($esp)
    Add-Theme $esp "animated"
    Edit-Theme $esp { param($t) $t.animation.entrance.duration_ms = 6000 }
} @{ TimeoutSec = 120; StopAfterSteps = $true; Steps = @(
        "wait:$drew", "key:down", "wait:nova-boot: entrance skipped", "wait:$($settled)1", "dump:$(Get-Screen 'entrance_key')") } @(
    (Lacks "Theme not used"), $stepsRan, (Lacks "$($settled)0"),
    (Check "settled screen equals nova-render-cli with Reboot selected" {
            param($l) Test-Golden $l (Join-Path $espRoot "key_during_entrance\$themeDir") (Get-Screen "entrance_key") $builtIns 1 $settledFlags
        })
)

# Frame times of the release build with heavy themes: a live background, a
# 300 px panel radius drawn every frame, entrance and breathe. The lines are
# in tests\out\vm-heavy_*_release.log.
function Edit-Heavy($t) {
    $t.menu.rect.x.pct = 10.0; $t.menu.rect.y.pct = 10.0
    $t.menu.rect.w.pct = 80.0; $t.menu.rect.h.pct = 85.0
    $t.menu.panel.radius = 300
}
Invoke-Scenario "heavy_starfield_release" {
    param($esp)
    Add-Theme $esp "starfield"
    Edit-Theme $esp { param($t) Edit-Heavy $t }
} @{ TimeoutSec = 120; StopAfterSteps = $true; Steps = @("wait:$drew", "wait:$animating", "wait:$animating", "wait:$animating") } @(
    (Lacks "Theme not used"), $stepsRan, (Matches "animating: \d+ frames in \d+ ms, average \d+\.\d ms")
) $true

Invoke-Scenario "heavy_matrix_release" {
    param($esp)
    Add-Theme $esp "starfield"
    Edit-Theme $esp { param($t) Edit-Heavy $t; $t.background.effect.kind = "matrix" }
} @{ TimeoutSec = 120; StopAfterSteps = $true; Steps = @("wait:$drew", "wait:$animating", "wait:$animating", "wait:$animating") } @(
    (Lacks "Theme not used"), $stepsRan, (Matches "animating: \d+ frames in \d+ ms, average \d+\.\d ms")
) $true

# The animated theme with the release build settles exactly as nova-render-cli draws it.
Invoke-Scenario "release_animated_golden" {
    param($esp)
    Add-Theme $esp "animated"
} @{ TimeoutSec = 120; StopAfterSteps = $true; Steps = @("wait:$($settled)0", "dump:$(Get-Screen 'release_animated')") } @(
    (Lacks "Theme not used"), $stepsRan,
    (Check "settled screen equals nova-render-cli --time 100000" {
            param($l) Test-Golden $l (Join-Path $espRoot "release_animated_golden\$themeDir") (Get-Screen "release_animated") $builtIns 0 $settledFlags
        })
) $true

# Grid layout with two columns: Left/Right move by one, Up/Down by a row.
# Entries: Fake tool, Firmware settings, Reboot (rows: 0 1 / 2).
Invoke-Scenario "grid_arrow_keys" {
    param($esp)
    Add-Theme $esp "basic"
    Edit-Theme $esp { param($t) $t.menu.layout = "grid"; $t.menu | Add-Member -NotePropertyName columns -NotePropertyValue 2 -Force }
    Add-FakeOs $esp "EFI\tools\fake.efi"
    Add-Config $esp "timeout = -1`r`n[entry]`r`ntitle = Fake tool`r`nkind = efi`r`npath = EFI/tools/fake.efi`r`n"
} @{ TimeoutSec = 120; StopAfterSteps = $true; Steps = @(
        "wait:$($settled)0", "key:right", "wait:$($settled)1", "key:left", "wait:$($settled)0",
        "key:down", "wait:$($settled)2", "key:up", "wait:$($settled)0") } @(
    (Lacks "Theme not used"), $stepsRan
)

# --- summary -----------------------------------------------------------------

$failed = @($results | Where-Object { -not $_.Passed })
Write-Host ""
Write-Host "$($results.Count - $failed.Count)/$($results.Count) passed"
if ($failed.Count -gt 0) {
    Write-Host ("Failed: " + (($failed | ForEach-Object { $_.Name }) -join ", ")) -ForegroundColor Red
    exit 1
}
exit 0
