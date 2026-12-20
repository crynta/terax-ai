# terax-shell-integration (PowerShell)
# Emits OSC 7 (cwd) + OSC 133 A/B/C/D so the host tracks cwd and prompt
# boundaries. C comes from a PSConsoleHostReadLine wrapper (PowerShell has no
# preexec hook).

# Under StrictMode, check that the global marker exists before reading it.
if ((Test-Path Variable:global:__TERAX_HOOKS_LOADED) -and
    $global:__TERAX_HOOKS_LOADED) { return }
$global:__TERAX_HOOKS_LOADED = $true
$global:__terax_readline_done = $false
$global:__terax_block_seen = $false
$global:__terax_command_name = $null
$global:__terax_last_error = [WeakReference]::new($null)
$global:__terax_last_native = $null

if ($env:TERAX_CLI -and (Test-Path -LiteralPath $env:TERAX_CLI -PathType Leaf)) {
    function global:terax {
        & $env:TERAX_CLI @args
    }
}

try {
    [Console]::InputEncoding  = [System.Text.UTF8Encoding]::new($false)
    [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
    $global:OutputEncoding    = [System.Text.UTF8Encoding]::new($false)
} catch {}

if (Test-Path Function:prompt) {
    Copy-Item Function:prompt Function:__terax_user_prompt -Force -ErrorAction SilentlyContinue
}

function global:__terax_urlencode {
    param([string]$s)
    $bytes = [System.Text.Encoding]::UTF8.GetBytes($s)
    $sb = [System.Text.StringBuilder]::new($bytes.Length)
    foreach ($b in $bytes) {
        if (($b -ge 0x30 -and $b -le 0x39) -or
            ($b -ge 0x41 -and $b -le 0x5A) -or
            ($b -ge 0x61 -and $b -le 0x7A) -or
            $b -eq 0x2F -or $b -eq 0x2E -or $b -eq 0x5F -or
            $b -eq 0x7E -or $b -eq 0x2D) {
            [void]$sb.Append([char]$b)
        } else {
            [void]$sb.AppendFormat('%{0:X2}', $b)
        }
    }
    $sb.ToString()
}

function global:__terax_direct_name([string]$text) {
    if ($text.Length -gt 1024) { return }
    $errors = $null
    $ast = [System.Management.Automation.Language.Parser]::ParseInput($text, [ref]$null, [ref]$errors)
    if ($errors.Count -or -not $ast.EndBlock -or $ast.EndBlock.Statements.Count -ne 1) { return }
    $pipeline = $ast.EndBlock.Statements[0]
    if ($pipeline -isnot [System.Management.Automation.Language.PipelineAst] -or
        $pipeline.PipelineElements.Count -ne 1) { return }
    $command = $pipeline.PipelineElements[0]
    if ($command -isnot [System.Management.Automation.Language.CommandAst] -or
        $command.InvocationOperator -eq 'Dot' -or $command.Redirections.Count) { return }
    foreach ($part in $command.CommandElements) {
        if ($part -is [System.Management.Automation.Language.ConstantExpressionAst] -or
            $part -is [System.Management.Automation.Language.VariableExpressionAst]) { continue }
        if ($part -is [System.Management.Automation.Language.CommandParameterAst] -and
            $null -eq $part.Argument) { continue }
        if ($part -isnot [System.Management.Automation.Language.ExpandableStringExpressionAst]) { return }
        foreach ($expression in $part.NestedExpressions) {
            if ($expression -isnot [System.Management.Automation.Language.VariableExpressionAst]) { return }
        }
    }
    $name = $command.GetCommandName()
    if (-not $name -and $command.CommandElements[0].Extent.Text -in '$env:ComSpec', '"$env:ComSpec"') {
        $name = $env:ComSpec
    }
    if (-not $name -or $name -match '^[\\/]{2}' -or
        [System.Management.Automation.WildcardPattern]::ContainsWildcardCharacters($name)) { return }
    return $name
}

function global:__terax_is_application([string]$name) {
    $lookup = $ExecutionContext.InvokeCommand
    if ($lookup.CommandNotFoundAction -or $lookup.PreCommandLookupAction -or
        $lookup.PostCommandLookupAction) { return $false }
    try {
        $resolved = Microsoft.PowerShell.Core\Get-Command -Name $name -ListImported -ErrorAction Ignore
        return $null -ne $resolved -and $resolved.CommandType -eq 'Application'
    } catch { return $false }
}

# Wrap PSConsoleHostReadLine (defined by PSReadLine) to emit OSC 133 C with
# the accepted command line just before execution. Installed lazily from
# prompt: PSReadLine may finish loading only after this profile has run.
function global:__terax_install_readline {
    if ($global:__terax_readline_done) { return }
    if (-not (Test-Path Function:PSConsoleHostReadLine)) { return }
    $global:__terax_readline_done = $true
    # global: is required -- a plain Function: copy made inside a function
    # lands in its local scope and vanishes when it returns, leaving the
    # wrapper calling a missing command on every read (empty-input loop).
    Copy-Item Function:PSConsoleHostReadLine Function:global:__terax_user_readline -Force
    function global:PSConsoleHostReadLine {
        $global:__terax_command_name = $null
        try {
            $line = __terax_user_readline
        } catch {
            # Self-heal: restore the original reader so a broken wrapper can
            # never lock the shell out of input.
            Copy-Item Function:__terax_user_readline Function:global:PSConsoleHostReadLine -Force
            return ''
        }
        try {
            if ($line -is [string] -and $line.Trim().Length -gt 0) {
                $global:__terax_block_seen = $true
                $esc = [char]27
                $cmd = $line -replace '[\x00-\x1F\x7F]', ' '
                if ($cmd.Length -gt 256) {
                    $cut = if ([char]::IsHighSurrogate($cmd[255])) { 255 } else { 256 }
                    $cmd = $cmd.Substring(0, $cut)
                }
                [Console]::Write("$esc]133;C;$cmd$esc\")
                $global:__terax_command_name = __terax_direct_name $line
            }
        } catch {}
        $global:__terax_last_error.Target = if ($Error.Count) { $Error[0] }
        $global:__terax_last_native = $ExecutionContext.SessionState.PSVariable.GetValue('global:LASTEXITCODE')
        $line
    }
}

function global:prompt {
    $private:promptStatus = $?
    $private:hadNativeStatus = Test-Path Variable:global:LASTEXITCODE
    $private:nativeStatus = if ($hadNativeStatus) { $global:LASTEXITCODE } else { $null }
    $private:teraxCurrentError = if ($Error.Count) { $Error[0] }
    $private:teraxCommandName = $global:__terax_command_name
    $global:__terax_command_name = $null
    __terax_install_readline
    if ($promptStatus) {
        $private:lec = 0
    } elseif ($teraxCommandName -and $nativeStatus -is [int] -and $nativeStatus -ne 0 -and
        $nativeStatus -ne $global:__terax_last_native -and
        [object]::ReferenceEquals($teraxCurrentError, $global:__terax_last_error.Target) -and
        (__terax_is_application $teraxCommandName)) {
        $private:lec = $nativeStatus
    } else {
        $private:lec = 1
    }
    $esc = [char]27

    $oscD = "$esc]133;D;$lec$esc\"
    $oscA = "$esc]133;A$esc\"
    $oscB = "$esc]133;B$esc\"

    $loc = Get-Location
    $osc7 = ''
    if ($loc.Provider.Name -eq 'FileSystem') {
        $cwd = $loc.ProviderPath -replace '\\','/'
        if ($cwd -match '^[A-Za-z]:') { $cwd = "/$cwd" }
        $cwdEnc = __terax_urlencode $cwd
        $hostName = [System.Environment]::MachineName
        $osc7 = "$esc]7;file://$hostName$cwdEnc$esc\"
    }

    # Block mode: the host renders its own input bar, so suppress the shell
    # prompt (markers only) and reserve the header/gap rows in the prompt
    # itself -- same layout contract as the zsh integration.
    if ($env:TERAX_BLOCKS) {
        $gap = if ($global:__terax_block_seen) { "`n`n" } else { "`n" }
        return "$oscD$oscA$osc7$gap$oscB"
    }

    $original = if (Test-Path Function:__terax_user_prompt) {
        try { & __terax_user_prompt } catch { "PS $((Get-Location).Path)> " }
    } else {
        "PS $((Get-Location).Path)> "
    }

    if ($hadNativeStatus) {
        $global:LASTEXITCODE = $nativeStatus
    } elseif (Test-Path Variable:global:LASTEXITCODE) {
        Remove-Variable -Name LASTEXITCODE -Scope Global
    }
    "$oscD$oscA$osc7${original}${oscB}"
}
