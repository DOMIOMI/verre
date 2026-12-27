# A minimal UI client over the WebSocket (docs/API.md). It never sends a prompt.

function Connect-Verre {
    param([string]$DataDir)
    $state = Get-Content (Join-Path $DataDir 'state.json') -Raw | ConvertFrom-Json
    $base = "127.0.0.1:$($state.port)"
    $auth = Invoke-RestMethod -Method Post -Uri "http://$base/api/auth/local" -ContentType 'application/json' `
        -Body (@{ token = $state.localToken } | ConvertTo-Json -Compress)
    $socket = [System.Net.WebSockets.ClientWebSocket]::new()
    [void]$socket.ConnectAsync([uri]"ws://$base/api/ws", [Threading.CancellationToken]::None).GetAwaiter().GetResult()
    $client = @{
        Socket  = $socket
        NextId  = 0
        Buffer  = [byte[]]::new(1MB)
        Pending = $null
        Frame   = [IO.MemoryStream]::new()
    }
    [void](Invoke-Verre $client 'app.hello' @{ clientName = 'verre-bench'; protocolVersion = 1; session = $auth.session })
    $client
}

# Returns the next message, or $null when none arrived in time. A read is never cancelled,
# because .NET aborts the socket with it.
function Read-VerreMessage {
    param($Client, [int]$TimeoutMs)
    $deadline = [Diagnostics.Stopwatch]::StartNew()
    while ($true) {
        if (-not $Client.Pending) {
            $segment = [ArraySegment[byte]]::new($Client.Buffer)
            $Client.Pending = $Client.Socket.ReceiveAsync($segment, [Threading.CancellationToken]::None)
        }
        $left = [math]::Max(0, $TimeoutMs - $deadline.ElapsedMilliseconds)
        if (-not $Client.Pending.Wait([int]$left)) { return $null }
        $result = $Client.Pending.Result
        $Client.Pending = $null
        if ($result.MessageType -eq 'Close') { throw 'The core closed the connection' }
        $Client.Frame.Write($Client.Buffer, 0, $result.Count)
        if ($result.EndOfMessage) {
            $text = [Text.Encoding]::UTF8.GetString($Client.Frame.ToArray())
            $Client.Frame.SetLength(0)
            return $text | ConvertFrom-Json -Depth 100
        }
    }
}

function Invoke-Verre {
    param($Client, [string]$Method, $Params = @{})
    $id = ++$Client.NextId
    $json = @{ id = $id; method = $Method; params = $Params } | ConvertTo-Json -Compress -Depth 10
    $bytes = [ArraySegment[byte]]::new([Text.Encoding]::UTF8.GetBytes($json))
    [void]$Client.Socket.SendAsync($bytes, 'Text', $true, [Threading.CancellationToken]::None).GetAwaiter().GetResult()
    while ($true) {
        $message = Read-VerreMessage $Client 120000
        if (-not $message) { throw "No answer to $Method" }
        if ($message.id -eq $id) {
            if ($message.error) { throw "${Method}: $($message.error.message)" }
            return $message.result
        }
    }
}

# Keeps reading events so the core's send queue does not back up.
function Wait-Verre {
    param($Client, [int]$Seconds)
    $watch = [Diagnostics.Stopwatch]::StartNew()
    while ($watch.Elapsed.TotalSeconds -lt $Seconds) { [void](Read-VerreMessage $Client 500) }
}

function Disconnect-Verre {
    param($Client)
    [void]$Client.Socket.CloseOutputAsync('NormalClosure', '', [Threading.CancellationToken]::None).GetAwaiter().GetResult()
    try { while (Read-VerreMessage $Client 2000) {} } catch {}
    $Client.Socket.Dispose()
}

# The long thread to open: the listed Claude Code or Codex session with the largest transcript.
# Both are read from disk, so opening one runs no agent turn.
function Select-LongThread {
    param($Threads)
    $sizes = @{}
    $claude = if ($env:CLAUDE_CONFIG_DIR) { $env:CLAUDE_CONFIG_DIR } else { Join-Path $HOME '.claude' }
    $codex = if ($env:CODEX_HOME) { $env:CODEX_HOME } else { Join-Path $HOME '.codex' }
    Get-ChildItem (Join-Path $claude 'projects') -Filter *.jsonl -Recurse -File -ErrorAction SilentlyContinue |
        ForEach-Object { $sizes["claude:$($_.BaseName)"] = $_.Length }
    Get-ChildItem (Join-Path $codex 'sessions') -Filter rollout-*.jsonl -Recurse -File -ErrorAction SilentlyContinue |
        ForEach-Object {
            if ($_.BaseName -match '([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})$') {
                $sizes["codex:$($Matches[1])"] = $_.Length
            }
        }
    $best = $Threads | Where-Object { $sizes.ContainsKey($_.id) } |
        Sort-Object { $sizes[$_.id] } -Descending | Select-Object -First 1
    if (-not $best) { return $null }
    @{ id = $best.id; agentId = $best.agentId; bytes = $sizes[$best.id] }
}
