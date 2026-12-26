# Build the Windows installer from the app folder build-zip.ps1 made, with
# Inno Setup. On GitHub's machines, then use it: install, start fscd, install
# again over the running one, uninstall, and check each step. With
# FSC_TEST_AGENTS=1 (ci.yml's "agents" box), also have Setup install each
# agent, from its maker's servers, and check that it answers.
#
#   packaging/windows/build-installer.ps1 <version> <out dir> [-NoTest]
#
# -NoTest: only build it. For a tag, as ci.yml has tried the same one on main.
# <out dir> is the one given to build-zip.ps1, which must have run first.
param(
    [Parameter(Mandatory)] [string] $Version,
    [Parameter(Mandatory)] [string] $Out,
    [switch] $NoTest
)
$ErrorActionPreference = "Stop"

$app = (Resolve-Path "$Out\CustardFish").Path
$iscc = (Get-Command iscc.exe -ErrorAction SilentlyContinue).Source
if (-not $iscc) { $iscc = "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe" }
if (-not (Test-Path $iscc)) { throw "no Inno Setup 6 ($iscc)" }

# The file's own version is numbers only: no "-ci".
$numbers = $Version -replace '-.*', ''
& $iscc /Qp "/DVersion=$Version" "/DFileVersion=$numbers" "/DAppDir=$app" "/O$Out" "$PSScriptRoot\fsc.iss"
if ($LASTEXITCODE -ne 0) { throw "Inno Setup failed" }
$setup = "$Out\CustardFish-$Version-windows-setup.exe"
$hash = (Get-FileHash -Algorithm SHA256 $setup).Hash.ToLower()
"$hash  $(Split-Path -Leaf $setup)" | Tee-Object -FilePath "$setup.sha256"

# The rest changes the account it runs in.
if ($NoTest -or -not $env:GITHUB_ACTIONS) { return }

$dir = "$env:LOCALAPPDATA\Programs\FishsticksAndCustard"
$models = "$env:LOCALAPPDATA\fsc\models"
$log = "$env:LOCALAPPDATA\fsc\state\fscd.log"
$startup = "$([Environment]::GetFolderPath('Startup'))\Custard Fish.lnk"
$menu = "$([Environment]::GetFolderPath('Programs'))\Custard Fish.lnk"
$desktop = "$([Environment]::GetFolderPath('Desktop'))\Custard Fish.lnk"
$entry = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\FishsticksAndCustard_is1"
$shell = New-Object -ComObject WScript.Shell

function Check([string] $what, [bool] $ok) {
    if (-not $ok) { throw "installer: $what" }
    Write-Output "ok: $what"
}
# PATH as written, %...% and all.
function UserPath { (Get-Item HKCU:\Environment).GetValue("Path", "", "DoNotExpandEnvironmentNames") }
function Install([string[]] $options, [string] $name) {
    $setupLog = "$Out\$name.log"
    $p = Start-Process $setup -PassThru -ArgumentList (@("/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/LOG=`"$setupLog`"") + $options)
    if (-not $p.WaitForExit(600000)) { Get-Content $setupLog -Tail 60; throw "installer: Setup never finished" }
    if ($p.ExitCode -ne 0) { Get-Content $setupLog -Tail 60; throw "installer: Setup ended with $($p.ExitCode)" }
}

# Small models, so this tests the download without 1 GB of it.
$config = "$env:APPDATA\fsc\config.toml"
New-Item -ItemType Directory -Force (Split-Path $config) | Out-Null
Set-Content -Encoding ascii $config "[voice]`nwhisper_model = `"tiny`"`nwake_model = `"`"`ncpu_model = `"`"`nlanguage = `"en`""
# A startup shortcut made by hand, as the README used to say to.
$old = $shell.CreateShortcut("$(Split-Path $startup)\fscd.exe - Shortcut.lnk")
$old.TargetPath = "$app\fscd.exe"
$old.Save()
# And Setup's own, by the name FSC had up to 0.31.
$oldMenu = "$(Split-Path $menu)\Fishsticks & Custard.lnk"
$oldStartup = "$(Split-Path $startup)\Fishsticks & Custard.lnk"
foreach ($link in $oldMenu, $oldStartup) {
    $old2 = $shell.CreateShortcut($link)
    $old2.TargetPath = "$dir\fscd.exe"
    $old2.Save()
}
$pathBefore = UserPath

Install '/TASKS="startup,desktopicon,models,fscpath"' "install"
Check "fscd.exe is there" (Test-Path "$dir\fscd.exe")
Check "Start menu shortcut" (Test-Path $menu)
Check "desktop icon" (Test-Path $desktop)
Check "starts at sign-in" ($shell.CreateShortcut($startup).Arguments -eq "--autostart")
Check "the hand-made startup shortcut is gone" (-not (Test-Path $old.FullName))
Check "the shortcuts by its old name are gone" (-not ((Test-Path $oldMenu) -or (Test-Path $oldStartup)))
Check "fsc is on the PATH" ((UserPath) -like "*$dir\bin*")
Check "the rest of the PATH is as it was" ((UserPath).StartsWith($pathBefore))
Check "the speech model was downloaded" (Test-Path "$models\ggml-tiny.bin")
Check "in the list of apps" ((Get-ItemProperty $entry).DisplayVersion -eq $Version)

# As after a tray update: newer files than the list of apps says.
Set-ItemProperty $entry DisplayVersion "0.0.1"
$fscd = Start-Process "$dir\fscd.exe" -PassThru
$up = $false
foreach ($i in 1..60) {
    & "$dir\bin\fsc.cmd" status *> $null
    if ($LASTEXITCODE -eq 0) { $up = $true; break }
    Start-Sleep -Milliseconds 500
}
Check "fscd answers fsc.cmd" $up
foreach ($i in 1..20) {
    if ((Get-ItemProperty $entry).DisplayVersion -ne "0.0.1") { break }
    Start-Sleep -Milliseconds 500
}
Check "fscd put its version in the list of apps" ((Get-ItemProperty $entry).DisplayVersion -eq $numbers)
Check "fscd looks where Claude installs itself" (Select-String -Quiet -SimpleMatch "$env:USERPROFILE\.local\bin" $log)

# Again, over the running one, with everything unticked.
Install '/MERGETASKS="!startup,!desktopicon,!models,!fscpath"' "again"
Check "Setup had the running fscd quit" $fscd.WaitForExit(1000)
Check "fscd quit by itself" (-not (Select-String -Quiet -SimpleMatch "ending it now" $log))
Check "no longer starts at sign-in" (-not (Test-Path $startup))
Check "no desktop icon" (-not (Test-Path $desktop))
Check "fsc is off the PATH" ((UserPath) -notlike "*FishsticksAndCustard*")

if ($env:FSC_TEST_AGENTS) {
    $agents = @(
        @{ key = "claude"; program = "$env:USERPROFILE\.local\bin\claude.exe"; arguments = "--version"; expect = "Claude Code" }
        @{ key = "codex"; program = "$dir\node\codex-acp.cmd"; arguments = "" }
        @{ key = "antigravity"; program = "$env:LOCALAPPDATA\agy\bin\agy.exe"; arguments = "acp" }
        @{ key = "opencode"; program = "$dir\node\opencode.cmd"; arguments = "acp" }
    )
    # The first thing fscd says to an ACP agent.
    $hello = '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1,"clientCapabilities":{}}}'
    foreach ($agent in $agents) {
        $key = $agent.key
        $began = Get-Date
        Install "/AGENT=$key", '/MERGETASKS="!startup,!desktopicon,!models,!fscpath"' "agent-$key"
        Write-Output "$key took $([int]((Get-Date) - $began).TotalSeconds) s"
        Check "$key is installed" (Test-Path $agent.program)
        Check "$key is the agent in the settings" ((Get-Content -Raw $config) -match "backend = `"$key`"")
        # cmd, as a .cmd needs it.
        $start = New-Object System.Diagnostics.ProcessStartInfo "cmd.exe", "/c `"`"$($agent.program)`" $($agent.arguments)`""
        $start.UseShellExecute = $false
        $start.RedirectStandardInput = $true
        $start.RedirectStandardOutput = $true
        $p = [System.Diagnostics.Process]::Start($start)
        $p.StandardInput.WriteLine($hello)
        $p.StandardInput.Flush()
        $line = $p.StandardOutput.ReadLineAsync()
        $answered = $line.Wait(90000)
        $p.Kill($true)
        Write-Output "$key says: $($line.Result)"
        $expect = if ($agent.expect) { $agent.expect } else { '"protocolVersion"' }
        Check "$key answers" ($answered -and "$($line.Result)".Contains($expect))
    }
    Check "the codex command works" ((& "$dir\bin\codex.cmd" --version) -match "codex")
    Check "agents' commands are on the PATH" ((UserPath) -like "*$dir\bin*")
    Check "Claude is on the PATH" ((UserPath) -like "*.local\bin*")
    Check "no Node.js on the PATH" ((UserPath) -notlike "*$dir\node*")
}

# The uninstaller goes on in a copy of itself: wait for the folder.
$node = Test-Path "$dir\node"
Set-Content "$dir\added-by-an-update.txt" "x"
Start-Process "$dir\unins000.exe" -ArgumentList "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART" -Wait
foreach ($i in 1..60) {
    if (-not (Test-Path $dir)) { break }
    Start-Sleep -Milliseconds 500
}
Check "uninstalled" (-not (Test-Path $dir))
Check "no Start menu shortcut" (-not (Test-Path $menu))
Check "not in the list of apps" (-not (Test-Path $entry))
Check "settings kept" (Test-Path $config)
Check "PATH is clean" ((UserPath) -notlike "*FishsticksAndCustard*")
if ($node) { Write-Output "(with the agents' Node.js folder)" }
