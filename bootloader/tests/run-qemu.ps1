<#
.SYNOPSIS
Boots a UEFI VM in QEMU (OVMF) from one or more folders and returns the serial log.

.DESCRIPTION
Each folder in -Esp becomes its own read-only FAT drive; the first one is the
boot volume (it should hold EFI\BOOT\BOOTX64.EFI). The firmware console is
captured from the serial port into tests\out\<Name>.log, whose text is
returned. QEMU is killed after -TimeoutSec; in that case a line
"[run-qemu] TIMEOUT after <n>s" is appended to the log.

-Keys are QEMU `sendkey` names (for example "down", "ret", "esc"), sent through
the QEMU monitor once the log contains -WaitFor (or right after start when
-WaitFor is empty). -ExtraArgs are passed to QEMU unchanged.

-Steps is a script run through the QEMU monitor instead of -Keys/-WaitFor,
one step per item, in order:
  wait:<text>   wait until the log contains <text> after the end of the text
                the previous wait matched
  key:<name>    send one QEMU `sendkey`
  keyuntil:<name>|<text>
                send <name> again and again (from power-on if it is the first
                step) until the log contains <text> after the last wait
  dump:<file>   save the screen to <file> (binary PPM) with `screendump`
  sleep:<ms>    pause
If the VM stops or times out before every step ran, a line
"[run-qemu] STEPS STOPPED at <step>" is appended to the log. With
-StopAfterSteps QEMU is stopped once every step ran (not a timeout).

Runs on Windows PowerShell 5.1 and PowerShell 7.

.EXAMPLE
.\run-qemu.ps1 -Esp C:\tmp\esp -Keys @("down","ret") -WaitFor "FAKE-OS STARTED"
.\run-qemu.ps1 -Esp C:\tmp\esp -Steps @("wait:drew theme", "dump:C:\tmp\a.ppm", "key:down")
#>
param(
    [Parameter(Mandatory = $true)][string[]]$Esp,
    [string[]]$Keys = @(),
    [string]$WaitFor = "",
    [int]$TimeoutSec = 60,
    [string]$Name = "",
    [string[]]$ExtraArgs = @(),
    [string[]]$Steps = @(),
    [switch]$StopAfterSteps,
    [string]$QemuDir = "C:\Program Files\qemu"
)

$ErrorActionPreference = "Stop"

$qemu = Join-Path $QemuDir "qemu-system-x86_64.exe"
$ovmfCode = Join-Path $QemuDir "share\edk2-x86_64-code.fd"
foreach ($f in @($qemu, $ovmfCode)) {
    if (-not (Test-Path $f)) { throw "Missing QEMU file: $f" }
}

# `powershell -File run-qemu.ps1 -Keys down,ret` passes one string "down,ret".
$Keys = @($Keys | ForEach-Object { $_ -split "," } | Where-Object { $_ -ne "" })
if ($Keys.Count -gt 0 -and $Steps.Count -gt 0) { throw "Use either -Keys or -Steps, not both" }
foreach ($step in $Steps) {
    if ($step -notmatch '^(wait|key|dump|sleep):.|^keyuntil:[^|]+\|.') { throw "Bad step: $step" }
}

$espDirs = @()
foreach ($dir in $Esp) {
    if (-not (Test-Path $dir -PathType Container)) { throw "ESP folder not found: $dir" }
    $espDirs += (Resolve-Path $dir).Path.TrimEnd('\')
}
if ($Name -eq "") { $Name = Split-Path $espDirs[0] -Leaf }

$outDir = Join-Path $PSScriptRoot "out"
New-Item -ItemType Directory -Force $outDir | Out-Null
$log = Join-Path $outDir "$Name.log"
$qemuErr = Join-Path $outDir "$Name.qemu-stderr.txt"
foreach ($f in @($log, $qemuErr)) { if (Test-Path $f) { Remove-Item $f -Force } }

# No variable-store pflash: without one OVMF keeps its variables in RAM,
# so every run starts from the same firmware state.
# QEMU option values escape a comma by doubling it.
function ConvertTo-QemuValue([string]$value) { return $value.Replace(",", ",,") }

$qemuArgs = @(
    "-machine", "q35", "-m", "512",
    "-drive", "if=pflash,format=raw,readonly=on,file=$(ConvertTo-QemuValue $ovmfCode)"
)
# Read-only FAT drives; virtio-blk because IDE disks refuse read-only backends.
for ($i = 0; $i -lt $espDirs.Count; $i++) {
    $bootIndex = ""
    if ($i -eq 0) { $bootIndex = ",bootindex=0" }
    $qemuArgs += @(
        "-drive", "if=none,id=esp$i,format=raw,readonly=on,file=fat:$(ConvertTo-QemuValue $espDirs[$i])",
        "-device", "virtio-blk-pci,drive=esp$i$bootIndex"
    )
}
$qemuArgs += @("-display", "none", "-serial", "file:$log", "-no-reboot")

$monitorPort = 0
if ($Keys.Count -gt 0 -or $Steps.Count -gt 0) {
    # Ask Windows for a free port, then hand it to QEMU's monitor.
    $probe = New-Object System.Net.Sockets.TcpListener ([System.Net.IPAddress]::Loopback), 0
    $probe.Start()
    $monitorPort = $probe.LocalEndpoint.Port
    $probe.Stop()
    $qemuArgs += @("-monitor", "tcp:127.0.0.1:$($monitorPort),server,nowait")
}
$qemuArgs += $ExtraArgs

# Start-Process joins arguments with spaces, so quote the ones that need it.
$argLine = ($qemuArgs | ForEach-Object {
        if ($_ -match '[\s"]') { '"' + $_.Replace('"', '\"') + '"' } else { $_ }
    }) -join " "

function Get-LogText {
    if (-not (Test-Path $log)) { return "" }
    # QEMU holds the file open for writing; open it shared.
    $stream = New-Object System.IO.FileStream $log, 'Open', 'Read', 'ReadWrite'
    try {
        $reader = New-Object System.IO.StreamReader $stream
        return $reader.ReadToEnd()
    } finally {
        $stream.Dispose()
    }
}

function Send-Keys {
    # The monitor may not be listening yet right after QEMU starts.
    $client = $null
    for ($try = 0; $null -eq $client; $try++) {
        try {
            $client = New-Object System.Net.Sockets.TcpClient "127.0.0.1", $monitorPort
        } catch {
            if ($try -ge 50) { throw }
            Start-Sleep -Milliseconds 100
        }
    }
    try {
        $writer = New-Object System.IO.StreamWriter $client.GetStream()
        $writer.AutoFlush = $true
        foreach ($key in $Keys) {
            $writer.Write("sendkey $key`n")
            Start-Sleep -Milliseconds 200
        }
    } finally {
        $client.Close()
    }
}

# One monitor connection for all steps; QEMU's TCP monitor takes one client at a time.
$monitor = $null
function Connect-Monitor {
    for ($try = 0; $null -eq $script:monitor; $try++) {
        try {
            $script:monitor = New-Object System.Net.Sockets.TcpClient "127.0.0.1", $monitorPort
        } catch {
            if ($try -ge 50) { throw }
            Start-Sleep -Milliseconds 100
        }
    }
    Read-MonitorPrompt
}

# Reads monitor output until the next "(qemu)" prompt, which QEMU prints once
# a command has finished.
function Read-MonitorPrompt {
    $stream = $script:monitor.GetStream()
    $buffer = New-Object byte[] 4096
    $text = ""
    $until = (Get-Date).AddSeconds(30)
    while (-not $text.Contains("(qemu)")) {
        if ($stream.DataAvailable) {
            $n = $stream.Read($buffer, 0, $buffer.Length)
            $text += [System.Text.Encoding]::ASCII.GetString($buffer, 0, $n)
        } elseif ((Get-Date) -gt $until) {
            throw "QEMU monitor did not answer"
        } else {
            Start-Sleep -Milliseconds 20
        }
    }
}

function Invoke-Monitor([string]$command) {
    if ($null -eq $script:monitor) { Connect-Monitor }
    $bytes = [System.Text.Encoding]::ASCII.GetBytes("$command`n")
    $script:monitor.GetStream().Write($bytes, 0, $bytes.Length)
    Read-MonitorPrompt
}

# Runs steps until one has to wait for log text that is not there yet.
$stepIndex = 0
$logCursor = 0
function Invoke-Steps {
    while ($script:stepIndex -lt $Steps.Count) {
        $kind, $arg = $Steps[$script:stepIndex] -split ":", 2
        switch ($kind) {
            "wait" {
                $at = (Get-LogText).IndexOf($arg, $script:logCursor)
                if ($at -lt 0) { return }
                $script:logCursor = $at + $arg.Length
            }
            "key" { Invoke-Monitor "sendkey $arg" }
            "keyuntil" {
                $key, $text = $arg -split "\|", 2
                if ((Get-LogText).IndexOf($text, $script:logCursor) -lt 0) {
                    Invoke-Monitor "sendkey $key"
                    return
                }
            }
            "dump" {
                $file = [System.IO.Path]::GetFullPath($arg)
                New-Item -ItemType Directory -Force (Split-Path $file -Parent) | Out-Null
                if (Test-Path $file) { Remove-Item $file -Force }
                # Forward slashes: inside quotes the monitor reads backslashes as escapes.
                Invoke-Monitor ('screendump "' + $file.Replace('\', '/') + '"')
            }
            "sleep" { Start-Sleep -Milliseconds ([int]$arg) }
        }
        $script:stepIndex++
    }
}

$proc = Start-Process -FilePath $qemu -ArgumentList $argLine -PassThru -NoNewWindow `
    -RedirectStandardError $qemuErr
$null = $proc.Handle  # keeps the handle so ExitCode is available later
$deadline = (Get-Date).AddSeconds($TimeoutSec)
$keysSent = ($Keys.Count -eq 0)
$timedOut = $false
$stopped = $false
try {
    while (-not $proc.HasExited) {
        if ((Get-Date) -gt $deadline) { $timedOut = $true; break }
        if (-not $keysSent -and ($WaitFor -eq "" -or (Get-LogText).Contains($WaitFor))) {
            Send-Keys
            $keysSent = $true
        }
        if (-not $proc.HasExited) { Invoke-Steps }
        if ($StopAfterSteps -and $stepIndex -ge $Steps.Count) { $stopped = $true; break }
        Start-Sleep -Milliseconds 100
    }
} finally {
    if ($null -ne $monitor) { $monitor.Close() }
    if (-not $proc.HasExited) {
        Stop-Process -Id $proc.Id -Force
        $proc.WaitForExit()
    }
}

if ($stepIndex -lt $Steps.Count) {
    Add-Content -Path $log -Value "[run-qemu] STEPS STOPPED at $($Steps[$stepIndex])" -Encoding ASCII
}
if ($timedOut) {
    Add-Content -Path $log -Value "[run-qemu] TIMEOUT after $($TimeoutSec)s" -Encoding ASCII
} elseif (-not $stopped -and $proc.ExitCode -ne 0) {
    throw "QEMU failed (exit $($proc.ExitCode)): $(Get-Content $qemuErr -Raw)"
}
return Get-LogText
