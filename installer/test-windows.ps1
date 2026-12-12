# Build the installer from the programs in $Programs, install, use and
# uninstall it. Changes the PATH of the current user, so it is meant for
# throwaway machines and refuses to run elsewhere.
param(
    [Parameter(Mandatory)] [string] $Programs,
    [Parameter(Mandatory)] [string] $Version,
    [Parameter(Mandatory)] [string] $Name
)
$ErrorActionPreference = 'Stop'
if ($env:CI -ne 'true') { throw 'This changes your PATH; it only runs in CI.' }

$iscc = "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe"
$full = (Resolve-Path $Programs).Path
& $iscc /Qp "/DVersion=$Version" "/DPrograms=$full" "/O$PWD" "/F$Name" "$PSScriptRoot\pellicula.iss"
if ($LASTEXITCODE) { throw "ISCC failed: $LASTEXITCODE" }

function Get-UserPath {
    (Get-Item HKCU:\Environment).GetValue('Path', '', 'DoNotExpandEnvironmentNames')
}
function Assert([bool] $Condition, [string] $What) {
    if (-not $Condition) { throw "FAILED: $What (PATH: $(Get-UserPath))" }
    "ok: $What"
}
function Invoke-Quietly([string] $Program) {
    $run = Start-Process $Program '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART' -Wait -PassThru
    if ($run.ExitCode) { throw "$Program failed: $($run.ExitCode)" }
}

$before = '%USERPROFILE%\my tools;C:\other'
Set-ItemProperty HKCU:\Environment Path $before -Type ExpandString
$folder = "$env:LOCALAPPDATA\Programs\Pellicula"

foreach ($round in 'first install', 'install over it') {
    Invoke-Quietly "$PWD\$Name.exe"
    Assert ((Get-UserPath) -ceq "$before;$folder") "$round adds the folder once and keeps the rest"
}
Assert ((Get-Item HKCU:\Environment).GetValueKind('Path') -eq 'ExpandString') 'variables in PATH still expand'

# What a new terminal gets: the PATH of the machine, then that of the user.
$env:PATH = [Environment]::GetEnvironmentVariable('Path', 'Machine') + ';' +
    [Environment]::GetEnvironmentVariable('Path', 'User')
Push-Location $env:SystemDrive\
Assert ((& cmd /d /c 'pellicula --version') -like 'pellicula *') 'a new terminal finds pellicula by name'
Pop-Location
Assert (Test-Path "$folder\pellicula-gui.exe") 'the app is beside it'
Assert (Test-Path "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Pellicula.lnk") 'the Start menu has it'

Invoke-Quietly "$folder\unins000.exe"
Assert ((Get-UserPath) -ceq $before) 'uninstalling restores PATH'
Assert (-not (Test-Path "$folder\pellicula.exe")) 'uninstalling removes the programs'
