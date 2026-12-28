# The one-line install on Windows, as `irm https://odnu.dev/install.ps1 | iex` runs it, in
# Windows PowerShell 5.1 and in PowerShell 7. The release is a copy served on this
# machine: the odnu.exe just built, its SHA256SUMS, and install.ps1 sent as bytes, as
# GitHub Pages sends a .ps1. Run it from the repository's root in PowerShell 7, with
# Python on PATH and that odnu.exe:
#
#   pwsh tests/windows-install.ps1 target\x86_64-pc-windows-msvc\release\odnu.exe
#
# The user's PATH gets a folder of the test's own while it runs, and is put back after.
param([Parameter(Mandatory = $true)] [string]$Odnu)
$ErrorActionPreference = 'Stop'

$root = Join-Path ([IO.Path]::GetTempPath()) ('odnu-it-' + (Get-Random))
$release = Join-Path $root 'release'
New-Item -ItemType Directory -Path $release | Out-Null
$asset = Join-Path $release 'odnu-windows-x86_64.exe'
Copy-Item -LiteralPath $Odnu -Destination $asset
Copy-Item -LiteralPath (Join-Path $PSScriptRoot '..\install.ps1') -Destination $release
$sums = Join-Path $release 'SHA256SUMS'
function Write-Sum([string]$Hash) {
    [IO.File]::WriteAllText($sums, "$Hash  odnu-windows-x86_64.exe`n")
}
Write-Sum (Get-FileHash -Algorithm SHA256 -LiteralPath $asset).Hash.ToLowerInvariant()
$want = & $asset --version

# The server and the state an Odnu started here uses: the test's own.
$env:ODNU_RUNTIME_DIR = Join-Path $root 'run'
$env:ODNU_STATE_DIR = Join-Path $root 'state'
$env:ODNU_CONFIG = Join-Path $root 'config.toml'
Remove-Item env:ODNU_SOCKET, env:ODNU_TERMINAL_ID -ErrorAction SilentlyContinue

$failed = 0
function Test-That([bool]$Holds, [string]$What) {
    if ($Holds) {
        Write-Host "ok: $What"
    } else {
        Write-Host "FAILED: $What"
        $script:failed++
    }
}

# The user's own PATH, as Windows keeps it.
function Get-UserPath {
    $key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment')
    try {
        [string]$key.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
    } finally {
        $key.Close()
    }
}
$key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment')
$hadPath = $null -ne $key.GetValue('Path')
$pathBefore = Get-UserPath
$kindBefore = [Microsoft.Win32.RegistryValueKind]::ExpandString
if ($hadPath) { $kindBefore = $key.GetValueKind('Path') }
$key.Close()

$port = 8642
$url = "http://127.0.0.1:$port"
$server = $null
$odnuServer = $null
try {
    $serve = Join-Path $root 'serve.py'
    Set-Content -LiteralPath $serve -Value @'
import functools, http.server, sys
class Files(http.server.SimpleHTTPRequestHandler):
    # GitHub Pages has no type of its own for .ps1, and sends it as bytes.
    extensions_map = {".ps1": "application/octet-stream", "": "application/octet-stream"}
    def log_message(self, *args):
        pass
handler = functools.partial(Files, directory=sys.argv[1])
http.server.ThreadingHTTPServer(("127.0.0.1", int(sys.argv[2])), handler).serve_forever()
'@
    $server = Start-Process -PassThru -NoNewWindow python -ArgumentList @("`"$serve`"", "`"$release`"", $port)
    $deadline = (Get-Date).AddSeconds(30)
    while ($true) {
        try {
            Invoke-WebRequest -Uri "$url/SHA256SUMS" -UseBasicParsing | Out-Null
            break
        } catch {
            if ((Get-Date) -gt $deadline) { throw "the release's copy isn't served at $url" }
            Start-Sleep -Milliseconds 200
        }
    }

    # The install as a person runs it: in a new PowerShell, read from the web and run.
    function Invoke-Install([string]$Shell, [string]$Dir, [hashtable]$Also = @{}) {
        $ErrorActionPreference = 'Continue'
        $env:ODNU_DOWNLOAD_URL = $url
        $env:ODNU_INSTALL_DIR = $Dir
        foreach ($name in $Also.Keys) { Set-Item "env:$name" $Also[$name] }
        try {
            $out = & $Shell -NoProfile -Command "irm $url/install.ps1 | iex; exit `$LASTEXITCODE" 2>&1 | Out-String
            $code = $LASTEXITCODE
        } finally {
            foreach ($name in $Also.Keys) { Remove-Item "env:$name" -ErrorAction SilentlyContinue }
        }
        Write-Host "--- $Shell, into ${Dir}: exit code $code"
        Write-Host $out.TrimEnd()
        # Lines a console might have wrapped, joined again.
        [pscustomobject]@{ Code = $code; Out = ($out -replace "`r?`n", '') }
    }
    function Get-Old([string]$Dir) {
        @(Get-ChildItem -LiteralPath $Dir -Filter '.odnu.old.*' -Force)
    }

    $one = Join-Path $root 'one'
    $run = Invoke-Install 'powershell' $one
    Test-That ($run.Code -eq 0) 'Windows PowerShell installs it'
    Test-That ($run.Out -match [regex]::Escape("$want is in $one")) 'and says where'
    Test-That ((& (Join-Path $one 'odnu.exe') --version) -eq $want) 'the odnu.exe it put there runs'
    Test-That (((Get-UserPath) -split ';')[0] -eq $one) "that folder comes first on the user's PATH"
    $pathWith = Get-UserPath
    $run = Invoke-Install 'powershell' $one
    Test-That ($run.Code -eq 0 -and (Get-UserPath) -eq $pathWith) 'a second install leaves PATH as it is'

    $two = Join-Path $root 'two'
    $run = Invoke-Install -Shell 'pwsh' -Dir $two -Also @{ ODNU_NO_MODIFY_PATH = '1' }
    Test-That ($run.Code -eq 0) 'PowerShell 7 installs it'
    Test-That ((Get-UserPath) -eq $pathWith) 'ODNU_NO_MODIFY_PATH leaves PATH as it is'
    Test-That ($run.Out -match "isn't on your PATH") 'and says the folder is not on it'

    # Over the odnu.exe a running server was started from: Windows won't write over it.
    $log = Join-Path $root 'server.log'
    $odnuServer = Start-Process -PassThru -NoNewWindow (Join-Path $one 'odnu.exe') -ArgumentList 'server', 'run' `
        -RedirectStandardOutput $log -RedirectStandardError "$log.err"
    $deadline = (Get-Date).AddSeconds(30)
    while ($true) {
        & (Join-Path $one 'odnu.exe') server status 2>$null | Out-Null
        if ($LASTEXITCODE -eq 0) { break }
        if ((Get-Date) -gt $deadline -or $odnuServer.HasExited) { throw "the server didn't start: $(Get-Content -Raw "$log.err")" }
        Start-Sleep -Milliseconds 200
    }
    $run = Invoke-Install 'pwsh' $one
    Test-That ($run.Code -eq 0) 'it installs over the odnu.exe a running server was started from'
    Test-That (-not $odnuServer.HasExited) 'and the server runs on'
    Test-That ((Get-Old $one).Count -eq 1) 'the old one waits beside the new one while it runs'
    Test-That ((& (Join-Path $one 'odnu.exe') --version) -eq $want) 'the new odnu.exe runs'
    & (Join-Path $one 'odnu.exe') server stop --kill | Out-Null
    Test-That ($odnuServer.WaitForExit(30000)) 'the server stops'
    $run = Invoke-Install 'powershell' $one
    Test-That ($run.Code -eq 0 -and (Get-Old $one).Count -eq 0) 'the next install clears the old one away'

    # A download that isn't the release's: nothing is installed.
    Write-Sum ('0' * 64)
    $three = Join-Path $root 'three'
    $run = Invoke-Install 'powershell' $three
    Test-That ($run.Code -eq 1) 'a download that does not match SHA256SUMS fails'
    Test-That ($run.Out -match "doesn't match the release's SHA256SUMS") 'and says why'
    Test-That (-not (Test-Path -LiteralPath (Join-Path $three 'odnu.exe'))) 'and installs nothing'
} finally {
    if ($odnuServer -and -not $odnuServer.HasExited) { $odnuServer.Kill() }
    if ($server -and -not $server.HasExited) { $server.Kill() }
    $key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment')
    if ($hadPath) {
        $key.SetValue('Path', $pathBefore, $kindBefore)
    } else {
        $key.DeleteValue('Path', $false)
    }
    $key.Close()
    Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue
}
if ($failed) {
    Write-Host "$failed failed"
    exit 1
}
Write-Host 'every check passed'
exit 0
