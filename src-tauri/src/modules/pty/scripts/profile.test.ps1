# Run in a fresh process with powershell.exe -NoProfile -File profile.test.ps1
# or pwsh -NoProfile -File profile.test.ps1.
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$profilePath = Join-Path $PSScriptRoot 'profile.ps1'
$env:TERAX_BLOCKS = ''
function global:prompt {
    Get-Variable -Name __terax_missing_prompt_variable -ErrorAction SilentlyContinue
    $global:LASTEXITCODE = 29
    'original prompt'
}

function Assert-Status([string]$Rendered, [int]$Expected, [int]$Native) {
    if (-not $Rendered.Contains("]133;D;$Expected$([char]27)\") -or $global:LASTEXITCODE -ne $Native) {
        throw "Expected OSC D=$Expected, LASTEXITCODE=$Native"
    }
}

# No Terax variables or native command status exist in a fresh shell.
. $profilePath
Get-Variable -Name __terax_missing_test_variable -ErrorAction SilentlyContinue
$first = prompt
if (-not $first.Contains("]133;D;1$([char]27)\")) {
    throw 'The first prompt lost the failed cmdlet status'
}
if (Test-Path Variable:global:LASTEXITCODE) {
    throw 'The first prompt created a native status'
}
if (-not $first.Contains('original prompt')) {
    throw 'The user prompt was replaced'
}

if ($env:OS -eq 'Windows_NT') { cmd.exe /d /c exit 17 } else { /bin/sh -c 'exit 17' }
$second = prompt
Assert-Status $second 17 17

Write-Output 'ok' | Out-Null
$third = prompt
Assert-Status $third 0 17

Get-Variable -Name __terax_missing_test_variable -ErrorAction SilentlyContinue
$failed = prompt
Assert-Status $failed 1 17
if (-not $failed.Contains('original prompt')) {
    throw 'The user prompt was lost after a failed cmdlet'
}

if ($env:OS -eq 'Windows_NT') { cmd.exe /d /c exit 17 } else { /bin/sh -c 'exit 17' }
$unchanged = prompt
Assert-Status $unchanged 1 17

$env:TERAX_BLOCKS = '1'
$initialBlock = prompt
Assert-Status $initialBlock 0 17
if (-not $initialBlock.Contains(']133;B') -or $initialBlock.Contains('original prompt') -or
    $initialBlock.Contains("`n`n")) {
    throw 'The initial block prompt rendered the shell prompt or an extra gap'
}

Get-Variable -Name __terax_missing_test_variable -ErrorAction SilentlyContinue | Out-Null
$failedPipeline = prompt
Assert-Status $failedPipeline 1 17

if ($env:OS -eq 'Windows_NT') { cmd.exe /d /c exit 25 } else { /bin/sh -c 'exit 25' }
Get-Variable -Name __terax_missing_test_variable -ErrorAction SilentlyContinue
$compound = prompt
Assert-Status $compound 1 25

if ($env:OS -eq 'Windows_NT') { cmd.exe /d /c exit 23 } else { /bin/sh -c 'exit 23' }
$nativeFailure = prompt
Assert-Status $nativeFailure 23 23

if ($env:OS -eq 'Windows_NT') { cmd.exe /d /c exit 0 } else { /bin/sh -c 'exit 0' }
$nativeSuccess = prompt
Assert-Status $nativeSuccess 0 0
Get-Variable -Name __terax_missing_test_variable -ErrorAction SilentlyContinue
$afterSuccess = prompt
Assert-Status $afterSuccess 1 0

# A second load must preserve the state collected by the readline hook.
$global:__terax_block_seen = $true
. $profilePath
if (-not (prompt).Contains("`n`n")) {
    throw 'Reloading the profile reset the block prompt'
}

$global:__terax_readline_done = $false
function global:PSConsoleHostReadLine {
    ('a' * 255) + [char]::ConvertFromUtf32(0x1F600) + 'b'
}
__terax_install_readline
$captured = [System.IO.StringWriter]::new()
$previous = [Console]::Out
[Console]::SetOut($captured)
try {
    $line = PSConsoleHostReadLine
} finally {
    [Console]::SetOut($previous)
}
$esc = [char]27
$expected = "$esc]133;C;$('a' * 255)$esc\"
if (-not [string]::Equals($captured.ToString(), $expected, [StringComparison]::Ordinal)) {
    throw 'The command label was cut inside a surrogate pair'
}
if ($line -cne (('a' * 255) + [char]::ConvertFromUtf32(0x1F600) + 'b')) {
    throw 'Truncating the label changed the submitted command'
}

function global:__terax_user_readline {
    'test-native; Get-Variable __terax_missing_test_variable -ErrorAction Ignore'
}
[Console]::SetOut($captured)
try {
    $null = PSConsoleHostReadLine
} finally {
    [Console]::SetOut($previous)
}
if ($env:OS -eq 'Windows_NT') { cmd.exe /d /c exit 34 } else { /bin/sh -c 'exit 34' }
Get-Variable -Name __terax_missing_test_variable -ErrorAction Ignore
$ignored = prompt
Assert-Status $ignored 1 34

if ($env:OS -eq 'Windows_NT') { cmd.exe /d /c exit 38 } else { /bin/sh -c 'exit 38' }
$next = prompt
Assert-Status $next 38 38
