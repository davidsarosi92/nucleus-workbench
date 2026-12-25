# SPDX-FileCopyrightText: 2026 Dávid Sárosi
# SPDX-License-Identifier: AGPL-3.0-only

# Installs nucleus workbench on Windows, for the user alone:
#
#   irm https://download.workbench.nucleusdb.org/install.ps1 | iex
#
# The release's installer (.msi), its SHA-256 checked against the release's
# SHA256SUMS, is run: the app goes to %LOCALAPPDATA%\Programs\Nucleus Workbench
# and into the Start menu, without an administrator. It updates itself from
# then on, and is removed in Settings, Apps.
#
#   $env:WORKBENCH_VERSION        a version (0.5.0) instead of the newest
#   $env:WORKBENCH_DOWNLOAD_URL   where the installer and SHA256SUMS are: a
#                                 mirror, or a folder made by package.sh
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
# Windows PowerShell does not offer it by itself everywhere.
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

$repo = 'davidsarosi92/nucleus-workbench'
$mirror = 'https://download.workbench.nucleusdb.org'
$suffix = '-windows-x86_64.msi'

# Windows on Arm runs it too, emulated.
if ($env:PROCESSOR_ARCHITECTURE -notin 'AMD64', 'ARM64') {
    throw "install.ps1: no package for $($env:PROCESSOR_ARCHITECTURE)"
}

function Get-File($from, $to) {
    if ($from -match '^https://') { Invoke-WebRequest -UseBasicParsing -Uri $from -OutFile $to }
    else { Copy-Item $from $to }
}

$tmp = Join-Path ([IO.Path]::GetTempPath()) ('nucleus-workbench-install-' + [Guid]::NewGuid())
New-Item -ItemType Directory $tmp | Out-Null
try {
    # The mirror first, then GitHub's release.
    if ($env:WORKBENCH_DOWNLOAD_URL) {
        $bases = @($env:WORKBENCH_DOWNLOAD_URL.TrimEnd('/', '\'))
    } elseif ($env:WORKBENCH_VERSION) {
        $v = 'v' + $env:WORKBENCH_VERSION.TrimStart('v')
        $bases = @("$mirror/releases/$v", "https://github.com/$repo/releases/download/$v")
    } else {
        $bases = @("$mirror/latest", 'github')
    }
    $base = $null
    foreach ($b in $bases) {
        try {
            if ($b -eq 'github') {
                # Previews are not what GitHub calls its latest: the first of the list is.
                $list = Invoke-RestMethod -UseBasicParsing "https://api.github.com/repos/$repo/releases?per_page=1"
                $b = "https://github.com/$repo/releases/download/$(@($list)[0].tag_name)"
            }
            Get-File "$b/SHA256SUMS" "$tmp\SHA256SUMS"
            $base = $b
            break
        } catch { Write-Host "no SHA256SUMS at $b" }
    }
    if (-not $base) { throw "install.ps1: could not download the release's SHA256SUMS" }

    $line = Get-Content "$tmp\SHA256SUMS" |
        Where-Object { $_ -match "^[0-9a-f]{64} [ *]nucleus-workbench-[0-9][^ ]*$([regex]::Escape($suffix))$" } |
        Select-Object -First 1
    if (-not $line) { throw "install.ps1: the release has no package *$suffix" }
    $sum = $line.Substring(0, 64)
    $file = $line.Substring(66)
    $version = $file.Substring('nucleus-workbench-'.Length, $file.Length - 'nucleus-workbench-'.Length - $suffix.Length)

    Write-Host "downloading nucleus workbench $version"
    Get-File "$base/$file" "$tmp\$file"
    $actual = (Get-FileHash -Algorithm SHA256 "$tmp\$file").Hash.ToLowerInvariant()
    if ($actual -ne $sum) { throw "install.ps1: $file does not match its SHA-256 in SHA256SUMS" }

    $p = Start-Process msiexec.exe -Wait -PassThru -ArgumentList '/i', "`"$tmp\$file`"", '/passive', '/norestart'
    if ($p.ExitCode -notin 0, 3010) { throw "install.ps1: the installer ended with $($p.ExitCode)" }
    Write-Host "installed nucleus workbench ${version}: it is in the Start menu"
} finally {
    Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
}
