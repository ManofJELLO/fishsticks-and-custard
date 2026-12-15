# Install an agent for fscd and sign in to it. Setup (fsc.iss) runs this in a
# window of its own, so it says what it's doing.
#
# Claude and Antigravity come from their makers' own install scripts. Codex
# (with codex-acp, which fscd talks to) and OpenCode come from npm, with a copy
# of Node.js of their own in -Node: nothing else on the PC uses or sees it.
param(
    [Parameter(Mandatory)] [ValidateSet("claude", "codex", "antigravity", "opencode")] [string] $Agent,
    # The app's node folder.
    [Parameter(Mandatory)] [string] $Node,
    # It's there already: only see to signing in.
    [switch] $Installed,
    [switch] $NoSignIn
)
$ErrorActionPreference = "Stop"
# Without this, Windows PowerShell's downloads crawl.
$ProgressPreference = "SilentlyContinue"
# Started from PowerShell 7, this has that one's modules, and then Windows'
# own PowerShell finds no Get-FileHash.
$env:PSModulePath = [Environment]::GetEnvironmentVariable("PSModulePath", "Machine")
# TLS 1.2, for an old Windows 10.
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor 3072

# The command each maker gives, in a PowerShell of its own.
function Run-Script([string] $url) {
    $tls = "[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor 3072"
    & "$PSHOME\powershell.exe" -NoProfile -ExecutionPolicy Bypass -Command "$tls; irm $url | iex"
    if ($LASTEXITCODE -ne 0) { throw "its installer ended with $LASTEXITCODE" }
}

function Get-Node {
    if (Test-Path "$Node\node.exe") { return }
    Write-Host "Getting Node.js, which it runs on..."
    $from = "https://nodejs.org/dist/latest-v26.x"
    $sums = (Invoke-WebRequest -UseBasicParsing "$from/SHASUMS256.txt").Content
    if ($sums -notmatch '(?m)^([0-9a-f]{64})  (node-v[0-9.]+-win-x64)\.zip\s*$') { throw "nodejs.org lists no Windows zip" }
    $want = $Matches[1]
    $name = $Matches[2]
    $new = "$Node.new"
    if (Test-Path $new) { Remove-Item -Recurse -Force $new }
    New-Item -ItemType Directory -Force $new | Out-Null
    Invoke-WebRequest -UseBasicParsing "$from/$name.zip" -OutFile "$new\node.zip"
    $got = (Get-FileHash -Algorithm SHA256 "$new\node.zip").Hash.ToLower()
    if ($got -ne $want) { throw "$name.zip isn't the file nodejs.org lists (SHA-256 $got, expected $want)" }
    # Windows' own tar: much faster than Expand-Archive on this many files.
    & "$env:SystemRoot\System32\tar.exe" -xf "$new\node.zip" -C $new
    if ($LASTEXITCODE -ne 0) { throw "couldn't unpack $name.zip" }
    if (Test-Path $Node) { Remove-Item -Recurse -Force $Node }
    Move-Item "$new\$name" $Node
    Remove-Item -Recurse -Force $new
}

function Install-Npm([string[]] $packages) {
    Get-Node
    Write-Host "Getting $($packages -join ' and ')..."
    $env:PATH = "$Node;$env:PATH"
    & "$Node\npm.cmd" install --global --prefix $Node --no-fund --no-audit --no-update-notifier $packages
    if ($LASTEXITCODE -ne 0) { throw "npm ended with $LASTEXITCODE" }
}

# $name where this put it, or wherever else it was found.
function Find-Program([string] $name, [string[]] $dirs) {
    foreach ($dir in $dirs) {
        foreach ($end in ".exe", ".cmd") { if (Test-Path "$dir\$name$end") { return "$dir\$name$end" } }
    }
    $found = Get-Command "$name.exe", "$name.cmd" -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($found) { return $found.Source }
}

# Sign in, unless the agent says it is already.
function Sign-In([string] $program, [string[]] $status, [string[]] $login) {
    if ($NoSignIn -or -not $program) { return }
    if ($status) {
        # Through cmd: here, what a program writes to stderr would be an error.
        cmd /c "`"`"$program`" $($status -join ' ') >nul 2>&1`""
        if ($LASTEXITCODE -eq 0) { Write-Host "Already signed in."; return }
    }
    Write-Host ""
    Write-Host "Now sign in, with the browser window that opens."
    Write-Host "To do it later, close this window."
    Write-Host ""
    & $program $login
}

try {
    switch ($Agent) {
        "claude" {
            if (-not $Installed) { Run-Script "https://claude.ai/install.ps1" }
            Sign-In (Find-Program "claude" "$env:USERPROFILE\.local\bin") ("auth", "status") ("auth", "login")
        }
        "codex" {
            if (-not $Installed) { Install-Npm "@openai/codex", "@agentclientprotocol/codex-acp" }
            Sign-In (Find-Program "codex" $Node, "$env:APPDATA\npm", "$env:LOCALAPPDATA\Programs\OpenAI\Codex\bin") ("login", "status") ("login")
        }
        "antigravity" {
            # It can't say whether it's signed in: ask only when it's new.
            if (-not $Installed) {
                Run-Script "https://antigravity.google/cli/install.ps1"
                Sign-In (Find-Program "agy" "$env:LOCALAPPDATA\agy\bin") $null ("acp", "--login")
            }
        }
        # Its free models need no account.
        "opencode" { if (-not $Installed) { Install-Npm "@opencode/cli" } }
    }
} catch {
    Write-Host ""
    Write-Host "That didn't work: $_" -ForegroundColor Red
    if (-not $NoSignIn) { Read-Host "Press Enter to go on" | Out-Null }
    exit 1
}
exit 0
