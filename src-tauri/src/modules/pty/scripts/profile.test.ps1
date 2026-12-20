# Run in a fresh process with powershell.exe -NoProfile -File profile.test.ps1
# or pwsh -NoProfile -File profile.test.ps1.
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$profilePath = Join-Path $PSScriptRoot 'profile.ps1'
$env:TERAX_BLOCKS = ''
function global:prompt { 'original prompt' }

# No Terax variables or native command status exist in a fresh shell.
. $profilePath
Get-Variable -Name __terax_missing_test_variable -ErrorAction SilentlyContinue
$first = prompt
if (-not $first.Contains(']133;D;1')) {
    throw 'The first prompt lost the failed cmdlet status'
}
if (-not $first.Contains('original prompt')) {
    throw 'The user prompt was replaced'
}

$global:LASTEXITCODE = 17
$second = prompt
if (-not $second.Contains(']133;D;17') -or $global:LASTEXITCODE -ne 17) {
    throw 'The prompt did not preserve the last native exit code'
}

$env:TERAX_BLOCKS = '1'
$initialBlock = prompt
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
    $null = PSConsoleHostReadLine
} finally {
    [Console]::SetOut($previous)
}
$payload = $captured.ToString()
$label = $payload.Substring($payload.IndexOf(']133;C;') + 7)
$label = $label.Substring(0, $label.IndexOf([string][char]27))
if ($label -ne ('a' * 255)) {
    throw 'The command label was cut inside a surrogate pair'
}
