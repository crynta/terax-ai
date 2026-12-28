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

if ($env:OS -eq 'Windows_NT') { cmd.exe /d /c exit 42 } else { /bin/sh -c 'exit 42' }
Get-Variable __terax_missing -ErrorAction Ignore
$withoutReader = prompt
Assert-Status $withoutReader 1 42

$env:TERAX_BLOCKS = '1'
$initialBlock = prompt
Assert-Status $initialBlock 0 42
if (-not $initialBlock.Contains(']133;B') -or $initialBlock.Contains('original prompt') -or
    $initialBlock.Contains("`n`n")) {
    throw 'The initial block prompt rendered the shell prompt or an extra gap'
}

$env:TERAX_BLOCKS = ''
function global:PSConsoleHostReadLine {
    if ($TestReaderStatus) {
        if ($env:OS -eq 'Windows_NT') { cmd.exe /d /c exit 17 } else { /bin/sh -c 'exit 17' }
    }
    if ($TestReaderError) {
        Get-Variable __terax_missing_reader_variable -ErrorAction SilentlyContinue
    }
    $TestInput
}
function Read-TestLine([string]$TestInput, [switch]$TestReaderStatus, [switch]$TestReaderError) {
    [Console]::SetOut($captured)
    try {
        $submitted = PSConsoleHostReadLine
    } finally {
        [Console]::SetOut($previous)
    }
    if ($submitted -cne $TestInput) { throw 'The reader changed the accepted command' }
}

$captured = [System.IO.StringWriter]::new()
$previous = [Console]::Out
__terax_install_readline
function Read-NativeExit([int]$Code) {
    if ($env:OS -eq 'Windows_NT') {
        Read-TestLine "cmd.exe /d /c exit $Code"
    } else {
        Read-TestLine "/bin/sh -c 'exit $Code'"
    }
}

Read-NativeExit 17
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

Read-NativeExit 17
if ($env:OS -eq 'Windows_NT') { cmd.exe /d /c exit 17 } else { /bin/sh -c 'exit 17' }
$unchanged = prompt
Assert-Status $unchanged 1 17

$env:TERAX_BLOCKS = '1'
Get-Variable -Name __terax_missing_test_variable -ErrorAction SilentlyContinue | Out-Null
$failedPipeline = prompt
Assert-Status $failedPipeline 1 17

if ($env:OS -eq 'Windows_NT') { cmd.exe /d /c exit 25 } else { /bin/sh -c 'exit 25' }
Get-Variable -Name __terax_missing_test_variable -ErrorAction SilentlyContinue
$compound = prompt
Assert-Status $compound 1 25

Read-NativeExit 23
if ($env:OS -eq 'Windows_NT') { cmd.exe /d /c exit 23 } else { /bin/sh -c 'exit 23' }
$nativeFailure = prompt
Assert-Status $nativeFailure 23 23

Read-NativeExit 0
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

$null = $captured.GetStringBuilder().Clear()
$TestInput = ('a' * 255) + [char]::ConvertFromUtf32(0x1F600) + 'b'
$TestReaderStatus = $false
$TestReaderError = $false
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

Read-TestLine 'test-native; Get-Variable __terax_missing_test_variable -ErrorAction Ignore'
if ($env:OS -eq 'Windows_NT') { cmd.exe /d /c exit 34 } else { /bin/sh -c 'exit 34' }
Get-Variable -Name __terax_missing_test_variable -ErrorAction Ignore
$ignored = prompt
Assert-Status $ignored 1 34

Read-NativeExit 38
if ($env:OS -eq 'Windows_NT') { cmd.exe /d /c exit 38 } else { /bin/sh -c 'exit 38' }
$next = prompt
Assert-Status $next 38 38

Read-TestLine 'Get-Variable __terax_missing_test_variable -ErrorAction Ignore' -TestReaderStatus
Get-Variable __terax_missing_test_variable -ErrorAction Ignore
$afterReader = prompt
Assert-Status $afterReader 1 17

if ($env:OS -eq 'Windows_NT') {
    Read-TestLine '& "$env:ComSpec" /d /c exit 23'
    & "$env:ComSpec" /d /c exit 23
} else {
    Read-TestLine "& '/bin/sh' -c 'exit 23'"
    & '/bin/sh' -c 'exit 23'
}
$callOperator = prompt
Assert-Status $callOperator 23 23

if ($env:OS -eq 'Windows_NT') {
    Read-TestLine 'cmd.exe /d /c exit 24 # comment (x)'
    cmd.exe /d /c exit 24
} else {
    Read-TestLine "/bin/sh -c 'exit 24' # comment (x)"
    /bin/sh -c 'exit 24'
}
$trailingComment = prompt
Assert-Status $trailingComment 24 24

function Invoke-TestFailure {
    [CmdletBinding()]param()
    if ($env:OS -eq 'Windows_NT') { cmd.exe /d /c exit 26 } else { /bin/sh -c 'exit 26' }
    $PSCmdlet.WriteError([System.Management.Automation.ErrorRecord]::new(
        [InvalidOperationException]::new(), 'TestFailure', 'InvalidOperation', $null))
}
Read-TestLine 'Invoke-TestFailure -ErrorAction Ignore'
Invoke-TestFailure -ErrorAction Ignore
$wrapped = prompt
Assert-Status $wrapped 1 26

if ($env:OS -eq 'Windows_NT') {
    Read-TestLine 'Get-Variable $(cmd.exe /d /c exit 30; "__terax_missing") -ErrorAction Ignore'
    Get-Variable $(cmd.exe /d /c exit 30; "__terax_missing") -ErrorAction Ignore
} else {
    Read-TestLine "Get-Variable `$(/bin/sh -c 'exit 30'; '__terax_missing') -ErrorAction Ignore"
    Get-Variable $(/bin/sh -c 'exit 30'; '__terax_missing') -ErrorAction Ignore
}
$nested = prompt
Assert-Status $nested 1 30

$lookup = {
    if ($env:OS -eq 'Windows_NT') { cmd.exe /d /c exit 41 } else { /bin/sh -c 'exit 41' }
    '__terax_missing'
}
Read-TestLine 'Get-Variable ($lookup.Invoke()) -ErrorAction Ignore'
Get-Variable ($lookup.Invoke()) -ErrorAction Ignore
$methodCall = prompt
Assert-Status $methodCall 1 41

function Test-InterruptedArgument {
    try {
        if ($env:OS -eq 'Windows_NT') {
            Read-TestLine 'cmd.exe /d /c echo outer $(cmd.exe /d /c exit 42; Get-Variable __terax_missing -ErrorAction Ignore; return)'
            cmd.exe /d /c echo outer $(cmd.exe /d /c exit 42; Get-Variable __terax_missing -ErrorAction Ignore; return)
        } else {
            Read-TestLine '/bin/sh -c "exit 0" $(/bin/sh -c "exit 42"; Get-Variable __terax_missing -ErrorAction Ignore; return)'
            /bin/sh -c 'exit 0' $(/bin/sh -c 'exit 42'; Get-Variable __terax_missing -ErrorAction Ignore; return)
        }
        throw 'The outer command should not run'
    } finally {
        $stopped = prompt
        Assert-Status $stopped 1 42
    }
}
Test-InterruptedArgument

if ($env:OS -eq 'Windows_NT') {
    Read-TestLine 'cmd.exe /d /c exit 27' -TestReaderError
    cmd.exe /d /c exit 27
} else {
    Read-TestLine "/bin/sh -c 'exit 27'" -TestReaderError
    /bin/sh -c 'exit 27'
}
$afterReaderError = prompt
Assert-Status $afterReaderError 27 27

$global:testLookups = 0
$originalHook = $ExecutionContext.InvokeCommand.CommandNotFoundAction
try {
    $ExecutionContext.InvokeCommand.CommandNotFoundAction = { $global:testLookups++ }
    Read-TestLine 'Unknown-TeraxTestCommand'
    if ($global:testLookups -ne 0) { throw 'Reading a command ran a lookup hook' }
    Get-Variable __terax_missing -ErrorAction Ignore
    $unknown = prompt
    Assert-Status $unknown 1 27
    if ($global:testLookups -ne 0) { throw 'Rendering the prompt ran a lookup hook' }
} finally {
    $ExecutionContext.InvokeCommand.CommandNotFoundAction = $originalHook
}

$env:TERAX_BLOCKS = ''
$global:nativeStatus = 'user'
function global:__terax_user_prompt { "status $nativeStatus" }
$custom = prompt
if (-not $custom.Contains('status user')) {
    throw 'The wrapper shadowed a user prompt variable'
}
