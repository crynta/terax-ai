# Run in a fresh process with powershell.exe -NoProfile -File profile.test.ps1
# or pwsh -NoProfile -File profile.test.ps1.
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$profilePath = Join-Path $PSScriptRoot 'profile.ps1'
$env:TERAX_BLOCKS = ''
function global:prompt {
    $global:LASTEXITCODE = 29
    'original prompt'
}

# No Terax variables or native command status exist in a fresh shell.
. $profilePath
Get-Variable -Name __terax_missing_test_variable -ErrorAction SilentlyContinue
$first = prompt
if (-not $first.Contains(']133;D;1')) {
    throw 'The first prompt lost the failed cmdlet status'
}
if (Test-Path Variable:global:LASTEXITCODE) {
    throw 'The first prompt created a native status'
}
if (-not $first.Contains('original prompt')) {
    throw 'The user prompt was replaced'
}

if ($env:OS -eq 'Windows_NT') { cmd /c exit 17 } else { /bin/sh -c 'exit 17' }
$second = prompt
if (-not $second.Contains(']133;D;17') -or $global:LASTEXITCODE -ne 17) {
    throw 'The prompt did not preserve the last native exit code'
}

Write-Output 'ok' | Out-Null
$third = prompt
if (-not $third.Contains(']133;D;0')) {
    throw 'The prompt reported a stale native exit code for a successful command'
}

if ($global:LASTEXITCODE -ne 17) {
    throw 'The prompt overwrote the last native status after a successful cmdlet'
}
$env:TERAX_BLOCKS = '1'
$initialBlock = prompt
if (-not $initialBlock.Contains(']133;D;0') -or $global:LASTEXITCODE -ne 17) {
    throw 'Block mode changed the last native status or reported it as a new failure'
}
if (-not $initialBlock.Contains(']133;B') -or $initialBlock.Contains('original prompt') -or
    $initialBlock.Contains("`n`n")) {
    throw 'The initial block prompt rendered the shell prompt or an extra gap'
}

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
