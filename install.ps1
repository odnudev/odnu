# Install Odnu on Windows: the latest release's odnu.exe, checked against the release's
# SHA256SUMS, into %USERPROFILE%\.local\bin, and that folder on your PATH. In PowerShell:
#
#   irm https://odnu.dev/install.ps1 | iex
#
# $env:ODNU_VERSION = 'v0.31.0' installs that release instead, $env:ODNU_INSTALL_DIR
# installs into another folder, and $env:ODNU_NO_MODIFY_PATH = '1' leaves PATH as it is.
# $env:ODNU_DOWNLOAD_URL takes the release's files from somewhere else, such as a copy
# served on this machine for a test. Nothing here needs an administrator, and everything
# runs inside Install-Odnu, called on the last line, so a download of this script cut
# short runs nothing. It runs in Windows PowerShell 5.1 and in PowerShell 7.

function Install-Odnu {
    [CmdletBinding()]
    param()
    $ErrorActionPreference = 'Stop'
    # Windows PowerShell draws a progress bar for each download, and slows it down to do so.
    $ProgressPreference = 'SilentlyContinue'
    # Windows PowerShell may not offer TLS 1.2 by itself, and GitHub asks for it.
    [Net.ServicePointManager]::SecurityProtocol =
        [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

    function Write-Say([string]$Text) {
        Write-Host "odnu: $Text"
    }

    # What a program prints, without what it says on stderr: Windows PowerShell would
    # stop at the first line there while errors stop this script.
    function Invoke-Quiet([string]$Program, [string[]]$Arguments) {
        $ErrorActionPreference = 'Continue'
        try {
            (& $Program @Arguments 2>$null) -join "`n"
        } catch {
            ''
        }
    }

    function Get-Download([string]$Url, [string]$File) {
        try {
            Invoke-WebRequest -Uri $Url -OutFile $File -UseBasicParsing
        } catch {
            throw "can't download $Url ($($_.Exception.Message))"
        }
    }

    # The same folder, however it's written: case, a slash at the end, %VARIABLES%.
    function Test-SameFolder([string]$One, [string]$Other) {
        $one = [Environment]::ExpandEnvironmentVariables($One).TrimEnd('\', '/')
        $other = [Environment]::ExpandEnvironmentVariables($Other).TrimEnd('\', '/')
        $one -eq $other
    }

    $tmp = $null
    try {
        $repo = 'https://github.com/odnudev/odnu'
        $version = 'latest'
        if ($env:ODNU_VERSION) { $version = $env:ODNU_VERSION }
        $dir = Join-Path $HOME '.local\bin'
        if ($env:ODNU_INSTALL_DIR) { $dir = $env:ODNU_INSTALL_DIR }

        $arch = $env:PROCESSOR_ARCHITECTURE
        # A 32-bit PowerShell on 64-bit Windows says x86 there, and the machine's here.
        if ($env:PROCESSOR_ARCHITEW6432) { $arch = $env:PROCESSOR_ARCHITEW6432 }
        $asset = 'odnu-windows-x86_64.exe'
        if ($arch -eq 'ARM64') {
            Write-Say 'this is an Arm PC: Windows 11 runs the x86_64 build on it'
        } elseif ($arch -ne 'AMD64') {
            throw "there's no Odnu build for Windows on $arch yet. With Rust, cargo install odnu --locked builds one."
        }

        if ($env:ODNU_DOWNLOAD_URL) {
            $base = $env:ODNU_DOWNLOAD_URL.TrimEnd('/')
            $from = $base
        } else {
            if ($version -eq 'latest') {
                $base = "$repo/releases/latest/download"
            } elseif ($version.StartsWith('v')) {
                $base = "$repo/releases/download/$version"
            } else {
                $base = "$repo/releases/download/v$version"
            }
            $from = "$repo/releases"
        }
        if (-not ($base.StartsWith('https://') -or $base -match '^http://(127\.0\.0\.1|localhost)(:\d+)?(/|$)')) {
            throw "Odnu is downloaded over HTTPS only, not from $base"
        }

        $tmp = Join-Path ([IO.Path]::GetTempPath()) ('odnu-install-' + [Guid]::NewGuid().ToString('N'))
        New-Item -ItemType Directory -Path $tmp | Out-Null
        Write-Say "downloading $asset ($version) from $from"
        $download = Join-Path $tmp $asset
        $sums = Join-Path $tmp 'SHA256SUMS'
        Get-Download "$base/$asset" $download
        Get-Download "$base/SHA256SUMS" $sums
        $want = $null
        foreach ($line in Get-Content -LiteralPath $sums) {
            $parts = $line.Trim() -split '\s+', 2
            if ($parts.Count -eq 2 -and $parts[1].TrimStart('*') -eq $asset) {
                $want = $parts[0].ToLowerInvariant()
            }
        }
        if (-not $want) { throw "$asset isn't in the release's SHA256SUMS" }
        $got = (Get-FileHash -Algorithm SHA256 -LiteralPath $download).Hash.ToLowerInvariant()
        if ($got -ne $want) {
            throw "the download doesn't match the release's SHA256SUMS (got $got, want $want): nothing installed"
        }

        # Copied in beside the old one and tried first: one that doesn't run here replaces
        # nothing.
        New-Item -ItemType Directory -Force -Path $dir | Out-Null
        $target = Join-Path $dir 'odnu.exe'
        $new = Join-Path $dir ".odnu.new.$PID.exe"
        Copy-Item -LiteralPath $download -Destination $new -Force
        $installed = Invoke-Quiet $new @('--version')
        if ($installed -notmatch '^odnu ') {
            Remove-Item -LiteralPath $new -Force -ErrorAction SilentlyContinue
            throw "$asset doesn't run on this machine: nothing installed"
        }
        # Windows won't write over a program while it runs, such as an Odnu server, but
        # lets it be renamed: the old one moves aside and runs on, and goes the next time.
        $old = Join-Path $dir ".odnu.old.$PID.exe"
        if (Test-Path -LiteralPath $target) {
            Move-Item -LiteralPath $target -Destination $old -Force
        }
        try {
            Move-Item -LiteralPath $new -Destination $target -Force
        } catch {
            if (Test-Path -LiteralPath $old) { Move-Item -LiteralPath $old -Destination $target -Force }
            Remove-Item -LiteralPath $new -Force -ErrorAction SilentlyContinue
            throw
        }
        Get-ChildItem -LiteralPath $dir -Filter '.odnu.old.*' -Force -ErrorAction SilentlyContinue |
            Remove-Item -Force -ErrorAction SilentlyContinue
        Write-Say "$installed is in $dir"

        # The user's own PATH, as Windows keeps it: %VARIABLES% stay as they are written.
        $key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment')
        try {
            $kept = [string]$key.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
            $entries = @($kept -split ';' | Where-Object { $_ -ne '' })
            $onPath = @($entries | Where-Object { Test-SameFolder $_ $dir }).Count -gt 0
            if (-not $onPath -and -not $env:ODNU_NO_MODIFY_PATH) {
                $kind = [Microsoft.Win32.RegistryValueKind]::ExpandString
                if ($kept) { $kind = $key.GetValueKind('Path') }
                $entries = @($dir) + $entries
                $key.SetValue('Path', ($entries -join ';'), $kind)
                $onPath = $true
                # Setting a variable this way tells Windows the environment has changed, so
                # the windows opened from now on have the new PATH.
                [Environment]::SetEnvironmentVariable('ODNU_INSTALLED', '1', 'User')
                [Environment]::SetEnvironmentVariable('ODNU_INSTALLED', $null, 'User')
                Write-Say "$dir is on your PATH now, in the windows you open from now on"
            }
        } finally {
            $key.Close()
        }
        if (-not $onPath) {
            Write-Say "$dir isn't on your PATH: add it in Settings, under Edit environment variables for your account"
        } else {
            if (-not @($env:Path -split ';' | Where-Object { $_ -and (Test-SameFolder $_ $dir) }).Count) {
                $env:Path = "$dir;$env:Path"
            }
            # Windows reads the machine's PATH first, then the user's.
            $machine = [string][Environment]::GetEnvironmentVariable('Path', 'Machine')
            foreach ($entry in @($machine -split ';') + $entries) {
                if (-not $entry) { continue }
                $first = $null
                foreach ($name in 'odnu.exe', 'odnu.cmd', 'odnu.bat') {
                    # An entry that isn't a folder's name at all is passed over.
                    try {
                        $file = Join-Path ([Environment]::ExpandEnvironmentVariables($entry)) $name
                        if (Test-Path -LiteralPath $file -PathType Leaf) {
                            $first = $file
                            break
                        }
                    } catch {
                        continue
                    }
                }
                if (-not $first) { continue }
                if (-not (Test-SameFolder $entry $dir)) {
                    Write-Say "another odnu comes first on your PATH, ${first}: remove it, or put $dir before it"
                }
                break
            }
        }

        # Another Odnu's server: the next one is this Odnu, and the agents keep running.
        $status = Invoke-Quiet $target @('server', 'status')
        if ($status -match '"version"\s*:\s*"([^"]+)"' -and "odnu $($Matches[1])" -ne $installed) {
            Write-Say "an odnu $($Matches[1]) server is running: odnu server stop, and the next odnu you run starts the new one (your agents keep running)"
        }
        Write-Say 'what Odnu does on Windows so far: https://odnu.dev/docs/install.html#on-windows'
        # Last, as each program run above leaves its own exit code here.
        $global:LASTEXITCODE = 0
    } catch {
        Write-Host "odnu: $($_.Exception.Message)"
        Write-Host 'odnu: stuck? Write to support@odnu.dev with what this printed.'
        $global:LASTEXITCODE = 1
    } finally {
        if ($tmp) { Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue }
    }
}

Install-Odnu
