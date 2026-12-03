# Starts and stops this checkout's test setup: the four mock APIs and, if asked,
# this checkout's debug build of Tickpane, wired to them. Every debug build has a
# "test identity" (its own data folders, single-instance key, credential entries
# and toast app ID, named after the checkout), so test copies of different
# checkouts and the user's installed copy never collide.
#
#   pwsh -NoProfile -File tools\rig.ps1 <command> [switches]
#
# Commands
#   identity [-Json]   this checkout's test identity, read from its debug exe
#   build              npx tauri build --debug --no-bundle (Rust on PATH for that call only)
#   start [-Build] [-Demo] [-NoCopy] [-AllowNoIdentity]
#                      picks five free ports (Todoist mock, Notion mock, Google mock,
#                      DevTools, Microsoft mock: the first four are a block of four and
#                      the Microsoft one is the block's first port plus four), starts the
#                      mocks, then the copy with the mock
#                      addresses and the DevTools port in ITS environment only, and
#                      writes .tickpane-test\rig.json (ports, PIDs, logs). -NoCopy starts
#                      only the mocks. Prints the line `$env:CDP_PORT='...'` for the tools.
#                      A sixth mock, the update server (tools\mock-updates.mjs), listens on
#                      the block's first port + 8 (files in .tickpane-test\updates, made if
#                      missing) and the copy gets TICKPANE_UPDATE_BASE=http://127.0.0.1:<that>;
#                      if .tickpane-test\update-key\test.key.pub exists (the public half of a
#                      throwaway test key, made by the tester) the copy also gets its text as
#                      TICKPANE_UPDATE_PUBKEY. The rig never makes or reads private keys. The
#                      update mock gets no proxy with -Proxy.
#                      The copy also gets TICKPANE_MARKDOWN_ROOT=<checkout>\.tickpane-test\vaults
#                      (folder created if missing): the only folder its Markdown source may
#                      open. Make test vaults there with tools\make-test-vault.mjs.
#                      -Proxy <script.mjs> puts a proxy of your own in front of each mock, for
#                      comparing the requests of two builds: each mock then listens on its port
#                      plus five (free by design: blocks are ten apart) and the script is started
#                      as `node <script> <port> <port+5> .tickpane-test\proxy-<mock>.jsonl` on the
#                      usual port, so the copy and the tools see the same addresses as without it.
#                      With -Proxy the mocks start fresh, unless the same script's proxies and
#                      the mocks behind them all still run (then only the copy is started).
#   stop [-Clean] [-CleanVaults]
#                      quits this checkout's copy (--quit, only if one runs) and stops the
#                      mocks it started. -Clean also deletes the identity's mock
#                      credentials, mock settings and cache folders and Run value, and keeps
#                      the test vaults. -CleanVaults deletes .tickpane-test\vaults (vaults,
#                      .pristine copies, junction targets); junctions are removed as links.
#   status             identity, ports, the Markdown root and which saved processes are alive
#   env                the CDP_PORT, mock address and Markdown root lines for a caller's own shell
#
# Safety: an exe that does not contain "--test-identity" is never run with that
# switch (an old build would start a full copy on the user's real token); run
# from a closed mock address with a timeout besides. Never touches the real
# credential entries, the Run value "Tickpane" or the user's installed copy.
# Exit code 1 on any failure.
param(
    [Parameter(Position = 0)][ValidateSet('identity', 'build', 'start', 'stop', 'status', 'env')][string]$Command,
    [switch]$Json,
    [switch]$Build,
    [switch]$Demo,
    [switch]$NoCopy,
    [switch]$AllowNoIdentity,
    [switch]$Clean,
    [switch]$CleanVaults,
    [string]$Proxy
)

$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$exe = Join-Path $root 'src-tauri\target\debug\tickpane.exe'
$stateDir = Join-Path $root '.tickpane-test'
$stateFile = Join-Path $stateDir 'rig.json'
$vaultsDir = Join-Path $stateDir 'vaults'
$updatesDir = Join-Path $stateDir 'updates'
$updateKeyFile = Join-Path $stateDir 'update-key\test.key.pub'
$rustBin = Join-Path $env:USERPROFILE '.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin'
$closed = 'http://127.0.0.1:9'

function Fail([string]$msg) { [Console]::Error.WriteLine($msg); exit 1 }

if (-not $Command) { Fail 'usage: tools\rig.ps1 identity|build|start|stop|status|env (see the header of this file)' }

# ---------- identity ----------

function Test-ExeKnowsIdentity([string]$path) {
    if (-not (Test-Path -LiteralPath $path)) { return $false }
    $bytes = [System.IO.File]::ReadAllBytes($path)
    $text = [System.Text.Encoding]::Latin1.GetString($bytes)
    return $text.Contains('--test-identity', [StringComparison]::Ordinal)
}

function Get-ExeIdentity([string]$path) {
    if (-not (Test-Path -LiteralPath $path)) { Fail "there is no debug build at $path; run: tools\rig.ps1 build" }
    if (-not (Test-ExeKnowsIdentity $path)) { Fail "this build does not know --test-identity (it is older than milestone 12); rebuild this checkout first: tools\rig.ps1 build" }
    $psi = [System.Diagnostics.ProcessStartInfo]::new($path)
    $psi.ArgumentList.Add('--test-identity')
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    foreach ($v in 'TICKPANE_API_BASE', 'TICKPANE_NOTION_API_BASE', 'TICKPANE_GOOGLE_API_BASE', 'TICKPANE_MICROSOFT_API_BASE', 'TICKPANE_UPDATE_BASE') { $psi.Environment[$v] = $closed }
    $p = [System.Diagnostics.Process]::Start($psi)
    $out = $p.StandardOutput.ReadToEndAsync()
    [void]$p.StandardError.ReadToEndAsync()
    if (-not $p.WaitForExit(10000)) {
        try { $p.Kill($true) } catch {}
        Fail 'tickpane.exe --test-identity did not finish within 10 s; it was stopped.'
    }
    $line = ($out.GetAwaiter().GetResult() -split "`r?`n" | Where-Object { $_.Trim() } | Select-Object -First 1)
    try { return ($line | ConvertFrom-Json) } catch { Fail "tickpane.exe --test-identity printed something that is not JSON: $line" }
}

function Read-State { if (Test-Path -LiteralPath $stateFile) { try { return (Get-Content -LiteralPath $stateFile -Raw | ConvertFrom-Json) } catch { return $null } } return $null }

# ---------- processes and ports ----------

function Get-CopyProcesses {
    $want = [System.IO.Path]::GetFullPath($exe)
    @(Get-CimInstance Win32_Process -Filter "Name='tickpane.exe'" | Where-Object { $_.ExecutablePath -and ([string]::Equals($_.ExecutablePath, $want, 'OrdinalIgnoreCase')) })
}

function Test-MockAlive($procId, [string]$file) {
    if (-not $procId) { return $false }
    $p = Get-CimInstance Win32_Process -Filter "ProcessId=$([int]$procId)" -ErrorAction SilentlyContinue
    return [bool]($p -and $p.CommandLine -and $p.CommandLine.Contains($file))
}

function Test-PortFree([int]$port) {
    $l = [System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback, $port)
    try { $l.Start(); return $true } catch { return $false } finally { try { $l.Stop() } catch {} }
}

function Get-Fnv1a([string]$s) {
    [uint32]$h = 2166136261
    foreach ($b in [System.Text.Encoding]::UTF8.GetBytes($s)) {
        $h = [uint32](([uint64]($h -bxor $b) * 16777619) % 4294967296)
    }
    return $h
}

function Wait-Http([string]$url, [int]$seconds) {
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.Elapsed.TotalSeconds -lt $seconds) {
        try { $r = Invoke-WebRequest -Uri $url -UseBasicParsing -TimeoutSec 2; if ($r.StatusCode -eq 200) { return $true } } catch {}
        Start-Sleep -Milliseconds 250
    }
    return $false
}

function Stop-Saved($procId, [string]$file) {
    if (Test-MockAlive $procId $file) { Stop-Process -Id ([int]$procId) -Force -ErrorAction SilentlyContinue; Wait-Process -Id ([int]$procId) -Timeout 5 -ErrorAction SilentlyContinue }
}

# Starts `cmd.exe /c node …` through WMI (no inherited pipes) and returns the node child's PID.
function Start-NodeChild([string]$cmd, [string]$what, [string]$err) {
    $r = Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{ CommandLine = $cmd; CurrentDirectory = $root }
    if ($r.ReturnValue -ne 0) { Fail "could not start $what (WMI error $($r.ReturnValue))." }
    $procId = $null
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.Elapsed.TotalSeconds -lt 10 -and -not $procId) {
        $kid = Get-CimInstance Win32_Process -Filter "ParentProcessId=$($r.ProcessId) AND Name='node.exe'" -ErrorAction SilentlyContinue | Select-Object -First 1
        if ($kid) { $procId = $kid.ProcessId } else { Start-Sleep -Milliseconds 200 }
    }
    if (-not $procId) { Fail "$what did not start; read $err" }
    return $procId
}

function Stop-Proxies($saved) {
    if (-not $saved -or -not $saved.proxies) { return }
    foreach ($p in $saved.proxies.PSObject.Properties) {
        if (Test-MockAlive $p.Value.pid $p.Value.file) { Stop-Saved $p.Value.pid $p.Value.file; "$($p.Name) proxy stopped" }
    }
}

# ---------- commands ----------

function Invoke-Build {
    Push-Location $root
    $oldPath = $env:PATH
    try {
        $env:PATH = "$rustBin;$oldPath"
        npx tauri build --debug --no-bundle
        if ($LASTEXITCODE -ne 0) { Fail "the build failed (exit $LASTEXITCODE); read its output above." }
    } finally { $env:PATH = $oldPath; Pop-Location }
}

function Write-Identity($id) {
    "name:            $(if ($null -eq $id.name) { '(none: this build would use the user''s own folders)' } else { $id.name })"
    "identifier:      $($id.identifier)"
    "product name:    $($id.productName)"
    "toast app ID:    $($id.toastAppId)"
    "config folder:   $($id.configFolder)"
    "cache folder:    $($id.cacheFolder)"
    "mock config:     $($id.mockConfigFolder)"
    "mock cache:      $($id.mockCacheFolder)"
    "webview folder:  $($id.webviewFolder)"
    "mock run value:  $($id.mockRunValue)"
    "mock credentials:"
    foreach ($c in $id.mockCredentials) { "  $c" }
}

function Start-Rig {
    if ($Build) { Invoke-Build }
    if ($NoCopy -and -not (Test-ExeKnowsIdentity $exe)) {
        # Mocks only: no exe will run, so the checkout's folder name stands in for the identity.
        $id = [pscustomobject]@{ name = (Split-Path $root -Leaf); mockCredentials = @() }
        Write-Warning 'the debug build has no --test-identity yet; ports are derived from the checkout folder name (mocks only).'
    } else { $id = Get-ExeIdentity $exe }
    if ($null -eq $id.name -and -not $AllowNoIdentity) { Fail 'this build has no test identity; it would collide with the user''s copy. Rebuild without TICKPANE_TEST_IDENTITY=off, or pass -AllowNoIdentity.' }
    $copies = Get-CopyProcesses
    if (-not $NoCopy -and $copies.Count -gt 0) { Fail "a copy of this checkout's debug build already runs (PID $($copies[0].ProcessId)); run tools\rig.ps1 stop first." }
    New-Item -ItemType Directory -Force $stateDir | Out-Null
    New-Item -ItemType Directory -Force $vaultsDir | Out-Null
    New-Item -ItemType Directory -Force $updatesDir | Out-Null

    $node = (Get-Command node -ErrorAction SilentlyContinue)
    if (-not $node) { Fail 'node is not on PATH; the mocks need it.' }
    $mocks = @(
        @{ key = 'todoist'; file = 'mock-todoist.mjs' }
        @{ key = 'notion'; file = 'mock-notion.mjs' }
        @{ key = 'google'; file = 'mock-google.mjs' }
        @{ key = 'microsoft'; file = 'mock-microsoft.mjs' }
        @{ key = 'updates'; file = 'mock-updates.mjs' }
    )
    # Which of the five ports (todoist, notion, google, devtools, microsoft) each mock listens on.
    $portIndex = @{ todoist = 0; notion = 1; google = 2; microsoft = 4 }
    $saved = Read-State
    $demoWord = if ($Demo) { 'demo' } else { '' }

    # Mocks of an earlier run: keep those that still run with the same demo setting, stop the rest.
    $alive = @{}
    # With -Proxy, or after a run that had proxies, every mock starts fresh (their ports differ).
    # Except when -Proxy names the same script as a run whose proxies and mocks all still run: then
    # they are kept as they are (to restart only the copy).
    if ($Proxy -and -not (Test-Path -LiteralPath $Proxy)) { Fail "the proxy script $Proxy does not exist." }
    $keepProxies = $false
    if ($Proxy -and $saved -and $saved.proxies -and [bool]$saved.demo -eq [bool]$Demo) {
        $keepProxies = $true
        foreach ($m in ($mocks | Where-Object { $_.key -ne 'updates' })) {
            $pp = $saved.proxies.($m.key)
            if (-not $pp -or $pp.file -ne (Split-Path $Proxy -Leaf) -or -not (Test-MockAlive $pp.pid $pp.file) -or -not (Test-MockAlive $saved.mocks.($m.key).pid $m.file)) { $keepProxies = $false }
        }
    }
    $freshMocks = -not $keepProxies -and ([bool]$Proxy -or ($saved -and $saved.proxies))
    if ($saved -and $saved.proxies -and -not $keepProxies) { Stop-Proxies $saved }
    foreach ($m in $mocks) {
        $pidSaved = if ($saved) { $saved.mocks.($m.key).pid } else { $null }
        if (Test-MockAlive $pidSaved $m.file) {
            if (-not $freshMocks -and [bool]$saved.demo -eq [bool]$Demo) { $alive[$m.key] = [int]$pidSaved } else { Stop-Saved $pidSaved $m.file }
        }
    }
    $savedDevtoolsHeld = $saved -and $copies.Count -gt 0

    # Ports: the saved ones if each is free or held by this rig's own process, else the next free block.
    # The block is four ports (todoist, notion, google, devtools: derived as before, so running rigs and
    # saved rig.json files keep working) plus the Microsoft mock's port, the block's first port + 4 (blocks
    # are ten apart, so it never meets another block). A rig.json from before the Microsoft mock has no
    # microsoft port: it is taken as todoist + 4 when that is free, else a new block is picked.
    $portKeys = @('todoist', 'notion', 'google', 'devtools', 'microsoft')
    function Test-BlockOk([int[]]$ports) {
        for ($i = 0; $i -lt 5; $i++) {
            $key = $portKeys[$i]
            $own = if ($key -eq 'devtools') { $savedDevtoolsHeld } else { $alive.ContainsKey($key) }
            if (-not $own -and -not (Test-PortFree $ports[$i])) { return $false }
        }
        # The update mock's port, the block's first + 8.
        if (-not $alive.ContainsKey('updates') -and -not (Test-PortFree ($ports[0] + 8))) { return $false }
        return $true
    }
    $ports = $null
    if ($saved -and $saved.ports) {
        $msPort = if ($saved.ports.microsoft) { [int]$saved.ports.microsoft } else { [int]$saved.ports.todoist + 4 }
        $sp = @([int]$saved.ports.todoist, [int]$saved.ports.notion, [int]$saved.ports.google, [int]$saved.ports.devtools, $msPort)
        if (Test-BlockOk $sp) { $ports = $sp }
    }
    if (-not $ports) {
        $name = if ($null -eq $id.name) { 'no-identity' } else { [string]$id.name }
        $base = 20000 + ([int]((Get-Fnv1a $name) % 1000)) * 10
        for ($k = 0; $k -lt 1000 -and -not $ports; $k++) {
            $b = 20000 + ((($base - 20000) + $k * 10) % 10000)
            $cand = @($b, ($b + 1), ($b + 2), ($b + 3), ($b + 4))
            # A block that is not one of the saved ones must have all five ports free of our own mocks too.
            $held = $false
            foreach ($m in $mocks) { if ($alive.ContainsKey($m.key)) { $held = $true } }
            if ($held) { foreach ($m in $mocks) { if ($alive.ContainsKey($m.key)) { Stop-Saved $alive[$m.key] $m.file; $alive.Remove($m.key) } } }
            $savedDevtoolsHeld = $false
            if (Test-BlockOk $cand) { $ports = $cand }
        }
        if (-not $ports) { Fail 'found no free block of five ports between 20000 and 29999.' }
    }

    $state = [ordered]@{
        checkout = $root; identity = $id; demo = [bool]$Demo
        ports = [ordered]@{ todoist = $ports[0]; notion = $ports[1]; google = $ports[2]; devtools = $ports[3]; microsoft = $ports[4] }
        mocks = [ordered]@{}; copy = $null; startedAt = (Get-Date).ToString('o')
    }
    if ($Proxy) { $state.proxies = [ordered]@{} }
    $i = 0
    foreach ($m in $mocks) {
        $port = if ($m.key -eq 'updates') { $ports[0] + 8 } else { $ports[$portIndex[$m.key]] }; $i++
        $mockPort = if ($Proxy -and $m.key -ne 'updates') { $port + 5 } else { $port }
        $out = Join-Path $stateDir "mock-$($m.key).out.log"; $err = Join-Path $stateDir "mock-$($m.key).err.log"
        if ($alive.ContainsKey($m.key)) { $procId = $alive[$m.key] }
        else {
            $demoArg = if ($m.key -eq 'updates') { " ""$updatesDir""" } elseif ($Demo) { ' demo' } else { '' }
            # Started through WMI so that the mock does not inherit this shell's output pipe (which would hang a caller that reads it).
            $cmd = "cmd.exe /c `"`"$($node.Source)`" `"$(Join-Path $PSScriptRoot $m.file)`" $mockPort$demoArg > `"$out`" 2> `"$err`"`""
            $procId = Start-NodeChild $cmd "the $($m.key) mock" $err
        }
        $state.mocks[$m.key] = [ordered]@{ pid = $procId; port = $mockPort; file = $m.file; out = $out; err = $err }
        if ($m.key -eq 'updates') {
            # The update mock has no proxy: it keeps its port (the block's first + 8) with or without -Proxy.
        } elseif ($keepProxies) {
            $state.proxies[$m.key] = $saved.proxies.($m.key)
        } elseif ($Proxy) {
            $plog = Join-Path $stateDir "proxy-$($m.key).jsonl"; $perr = Join-Path $stateDir "proxy-$($m.key).err.log"
            if (-not (Wait-Http "http://127.0.0.1:$mockPort/control/state" 15)) { Fail "the $($m.key) mock did not answer on port $mockPort; read $err" }
            $pcmd = "cmd.exe /c `"`"$($node.Source)`" `"$([System.IO.Path]::GetFullPath($Proxy))`" $port $mockPort `"$plog`" > `"$perr.out`" 2> `"$perr`"`""
            $ppid = Start-NodeChild $pcmd "the $($m.key) proxy" $perr
            $state.proxies[$m.key] = [ordered]@{ pid = $ppid; port = $port; target = $mockPort; file = (Split-Path $Proxy -Leaf); log = $plog }
        }
        if (-not (Wait-Http "http://127.0.0.1:$port/control/state" 15)) {
            ($state | ConvertTo-Json -Depth 6) | Set-Content -LiteralPath $stateFile
            Fail "the $($m.key) mock did not answer on port $port; read $err"
        }
    }

    if (-not $NoCopy) {
        $out = Join-Path $stateDir 'copy.out.log'; $err = Join-Path $stateDir 'copy.err.log'
        # The variables are set in this script's own process only for the
        # moment of the start, and put back after it: never in the caller's
        # shell. The copy starts through cmd.exe with ShellExecute, which
        # hands it no handles of ours: a copy that inherited the caller's
        # output pipe (Start-Process -Redirect… does that one level down)
        # would keep the caller waiting until the copy quits. cmd writes its
        # output to the two files; it has a hidden window, so no console shows.
        $copyEnv = [ordered]@{
            TICKPANE_API_BASE = "http://127.0.0.1:$($ports[0])"
            TICKPANE_NOTION_API_BASE = "http://127.0.0.1:$($ports[1])"
            TICKPANE_GOOGLE_API_BASE = "http://127.0.0.1:$($ports[2])"
            TICKPANE_MICROSOFT_API_BASE = "http://127.0.0.1:$($ports[4])"
            WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = "--remote-debugging-port=$($ports[3])"
            TICKPANE_UPDATE_BASE = "http://127.0.0.1:$($ports[0] + 8)"
            TICKPANE_MARKDOWN_ROOT = $vaultsDir
        }
        # The throwaway test key's public half, if the tester made one (the rig never makes or reads private keys).
        if (Test-Path -LiteralPath $updateKeyFile) { $copyEnv['TICKPANE_UPDATE_PUBKEY'] = (Get-Content -LiteralPath $updateKeyFile -Raw).Trim() }
        $before = @{}
        foreach ($k in $copyEnv.Keys) { $before[$k] = [Environment]::GetEnvironmentVariable($k); [Environment]::SetEnvironmentVariable($k, $copyEnv[$k]) }
        try {
            $psi = [System.Diagnostics.ProcessStartInfo]::new('cmd.exe', "/c `"`"$exe`" > `"$out`" 2> `"$err`"`"")
            $psi.UseShellExecute = $true
            $psi.WindowStyle = [System.Diagnostics.ProcessWindowStyle]::Hidden
            $psi.WorkingDirectory = $root
            [void][System.Diagnostics.Process]::Start($psi)
        } finally {
            foreach ($k in $copyEnv.Keys) { [Environment]::SetEnvironmentVariable($k, $before[$k]) }
        }
        $copyPid = $null
        $sw = [System.Diagnostics.Stopwatch]::StartNew()
        while ($sw.Elapsed.TotalSeconds -lt 30 -and -not $copyPid) { $c = Get-CopyProcesses; if ($c.Count) { $copyPid = $c[0].ProcessId }; Start-Sleep -Milliseconds 250 }
        $state.copy = [ordered]@{ pid = $copyPid; exe = $exe; out = $out; err = $err }
        ($state | ConvertTo-Json -Depth 6) | Set-Content -LiteralPath $stateFile
        if (-not $copyPid) { Fail "the copy did not start; read $err" }
        if (-not (Wait-Http "http://127.0.0.1:$($ports[3])/json/list" 30)) { Fail "the copy's DevTools port $($ports[3]) did not answer within 30 s; read $err" }
    } else {
        ($state | ConvertTo-Json -Depth 6) | Set-Content -LiteralPath $stateFile
    }

    "rig started for '$($id.name)'$(if ($Demo) { ' (demo data)' })"
    "  todoist mock  http://127.0.0.1:$($ports[0])"
    "  notion mock   http://127.0.0.1:$($ports[1])"
    "  google mock   http://127.0.0.1:$($ports[2])"
    "  microsoft mock http://127.0.0.1:$($ports[4])"
    "  update mock   http://127.0.0.1:$($ports[0] + 8)  (files in $updatesDir)"
    "  devtools      $($ports[3])$(if ($NoCopy) { ' (no copy started)' })"
    "  markdown root $vaultsDir$(if ($NoCopy) { ' (not passed: no copy started)' })"
    "  state file    $stateFile"
    "for the other tools:  `$env:CDP_PORT='$($ports[3])'"
}

function Remove-Clean($id) {
    Add-Type -Namespace TpRig -Name Cred -MemberDefinition '[System.Runtime.InteropServices.DllImport("advapi32.dll", CharSet = System.Runtime.InteropServices.CharSet.Unicode, SetLastError = true)] public static extern bool CredDeleteW(string target, int type, int flags);'
    foreach ($c in $id.mockCredentials) {
        if ($c -notlike '*(mock API)*' -or -not $c.StartsWith('Tickpane test ')) { Write-Warning "refusing to delete credential '$c': not a test mock entry"; continue }
        if ([TpRig.Cred]::CredDeleteW($c, 1, 0)) { "deleted credential: $c" } else { "credential not present: $c" }
    }
    if ($null -eq $id.name) { Write-Warning 'no identity name: folders and Run value are left alone.'; return }
    $suffix = "\com.bostan7.tickpane.test-$($id.name)\mock"
    foreach ($f in $id.mockConfigFolder, $id.mockCacheFolder) {
        if ($f -and $f.EndsWith($suffix, 'OrdinalIgnoreCase')) {
            if (Test-Path -LiteralPath $f) { Remove-Item -LiteralPath $f -Recurse -Force; "deleted folder: $f" } else { "folder not present: $f" }
        } else { Write-Warning "refusing to delete folder '$f': it does not end in $suffix" }
    }
    $rv = $id.mockRunValue
    if ($rv -and $rv -ne 'Tickpane' -and $rv.StartsWith('Tickpane test ') -and $rv.Contains('(mock API)')) {
        foreach ($key in 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run', 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run') {
            if (Get-ItemProperty -LiteralPath $key -Name $rv -ErrorAction SilentlyContinue) { Remove-ItemProperty -LiteralPath $key -Name $rv; "removed value '$rv' under $key" }
        }
    } else { Write-Warning "refusing to touch Run value '$rv'" }
}

function Remove-Vaults {
    # Only <checkout>\.tickpane-test\vaults, checked by its resolved path.
    $want = [System.IO.Path]::GetFullPath($vaultsDir)
    $rootFull = [System.IO.Path]::GetFullPath($root).TrimEnd('\')
    if ($want -ne "$rootFull\.tickpane-test\vaults") { Write-Warning "refusing to delete '$want': it is not this checkout's .tickpane-test\vaults"; return }
    if (-not (Test-Path -LiteralPath $want)) { "vaults folder not present: $want"; return }
    # Junctions and symlinks first, removed as links (a non-recursive Directory.Delete on a reparse point deletes only the link).
    foreach ($d in @(Get-ChildItem -LiteralPath $want -Recurse -Force -Directory -ErrorAction SilentlyContinue | Where-Object { $_.Attributes -band [System.IO.FileAttributes]::ReparsePoint })) {
        [System.IO.Directory]::Delete($d.FullName); "removed link: $($d.FullName)"
    }
    # A read-only file (the odd vault has one) would stop Remove-Item.
    Get-ChildItem -LiteralPath $want -Recurse -Force -File -ErrorAction SilentlyContinue | Where-Object { $_.IsReadOnly } | ForEach-Object { $_.IsReadOnly = $false }
    Remove-Item -LiteralPath $want -Recurse -Force
    "deleted folder: $want"
}

function Stop-Rig {
    $saved = Read-State
    $copies = Get-CopyProcesses
    if ($copies.Count -gt 0) {
        # --quit only when a copy of this identity runs: with none it would start a full copy.
        $psi = [System.Diagnostics.ProcessStartInfo]::new($exe)
        $psi.ArgumentList.Add('--quit')
        $psi.UseShellExecute = $false; $psi.CreateNoWindow = $true
        if ($saved) {
            $psi.Environment['TICKPANE_API_BASE'] = "http://127.0.0.1:$($saved.ports.todoist)"
            $psi.Environment['TICKPANE_NOTION_API_BASE'] = "http://127.0.0.1:$($saved.ports.notion)"
            $psi.Environment['TICKPANE_GOOGLE_API_BASE'] = "http://127.0.0.1:$($saved.ports.google)"
            # A rig.json from before the Microsoft mock has no port for it: the closed address.
            $psi.Environment['TICKPANE_MICROSOFT_API_BASE'] = if ($saved.ports.microsoft) { "http://127.0.0.1:$($saved.ports.microsoft)" } else { $closed }
            $psi.Environment['TICKPANE_UPDATE_BASE'] = "http://127.0.0.1:$($saved.ports.todoist + 8)"
        } else { foreach ($v in 'TICKPANE_API_BASE', 'TICKPANE_NOTION_API_BASE', 'TICKPANE_GOOGLE_API_BASE', 'TICKPANE_MICROSOFT_API_BASE', 'TICKPANE_UPDATE_BASE') { $psi.Environment[$v] = $closed } }
        $q = [System.Diagnostics.Process]::Start($psi)
        if (-not $q.WaitForExit(10000)) { try { $q.Kill($true) } catch {} }
        $sw = [System.Diagnostics.Stopwatch]::StartNew()
        while ($sw.Elapsed.TotalSeconds -lt 15 -and (Get-CopyProcesses).Count -gt 0) { Start-Sleep -Milliseconds 250 }
        if ((Get-CopyProcesses).Count -gt 0) { Fail 'the copy did not leave within 15 s after --quit; close it by hand.' }
        'copy stopped'
    } else { 'no copy of this checkout is running' }
    if ($saved) {
        foreach ($k in 'todoist', 'notion', 'google', 'microsoft', 'updates') {
            $m = $saved.mocks.$k
            if ($m -and (Test-MockAlive $m.pid $m.file)) { Stop-Saved $m.pid $m.file; "$k mock stopped" }
        }
        Stop-Proxies $saved
    }
    if ($CleanVaults) { Remove-Vaults }
    if ($Clean) {
        $id = if ($saved -and $saved.identity) { $saved.identity } else { Get-ExeIdentity $exe }
        Remove-Clean $id
    }
    if ($saved -and (Test-Path -LiteralPath $stateFile)) {
        $saved | Add-Member -NotePropertyName stoppedAt -NotePropertyValue (Get-Date).ToString('o') -Force
        $saved.copy = $null
        ($saved | ConvertTo-Json -Depth 6) | Set-Content -LiteralPath $stateFile
    }
}

function Show-Status {
    $s = Read-State
    if (-not $s) { 'no rig state (tools\rig.ps1 start has not run in this checkout)'; return }
    "identity:  $($s.identity.name)    started: $($s.startedAt)"
    foreach ($k in 'todoist', 'notion', 'google', 'microsoft', 'updates') {
        $m = $s.mocks.$k
        if (-not $m) { "$($k.PadRight(9)) (not in this rig.json: it was written before this mock existed; run start)"; continue }
        "$($k.PadRight(9)) port $($m.port)  pid $($m.pid)  $(if (Test-MockAlive $m.pid $m.file) { 'alive' } else { 'not running' })"
    }
    if ($s.proxies) {
        foreach ($p in $s.proxies.PSObject.Properties) { "$("$($p.Name) proxy".PadRight(9)) port $($p.Value.port) -> $($p.Value.target)  pid $($p.Value.pid)  $(if (Test-MockAlive $p.Value.pid $p.Value.file) { 'alive' } else { 'not running' })  log $($p.Value.log)" }
    }
    $c = Get-CopyProcesses
    "copy      $(if ($c.Count) { "pid $($c[0].ProcessId) alive" } else { 'not running' })"
    "devtools  port $($s.ports.devtools)  `$env:CDP_PORT='$($s.ports.devtools)'"
    "markdown  root $vaultsDir  ($(if (Test-Path -LiteralPath $vaultsDir) { 'exists' } else { 'not created yet' }))"
}

switch ($Command) {
    'identity' { $id = Get-ExeIdentity $exe; if ($Json) { $id | ConvertTo-Json -Depth 5 -Compress } else { Write-Identity $id } }
    'build' { Invoke-Build }
    'start' { Start-Rig }
    'stop' { Stop-Rig }
    'status' { Show-Status }
    'env' {
        $s = Read-State
        if (-not $s) { Fail 'no rig state; run tools\rig.ps1 start first.' }
        "`$env:CDP_PORT='$($s.ports.devtools)'"
        "`$env:TICKPANE_API_BASE='http://127.0.0.1:$($s.ports.todoist)'"
        "`$env:TICKPANE_NOTION_API_BASE='http://127.0.0.1:$($s.ports.notion)'"
        "`$env:TICKPANE_GOOGLE_API_BASE='http://127.0.0.1:$($s.ports.google)'"
        if ($s.ports.microsoft) { "`$env:TICKPANE_MICROSOFT_API_BASE='http://127.0.0.1:$($s.ports.microsoft)'" } else { "# no Microsoft mock in this rig.json; run tools\rig.ps1 start" }
        "`$env:TICKPANE_UPDATE_BASE='http://127.0.0.1:$([int]$s.ports.todoist + 8)'"
        "`$env:TICKPANE_MARKDOWN_ROOT='$vaultsDir'"
    }
}
