# Loads the NSH web build in headless Edge emulating a phone, through the
# DevTools protocol: load timings, memory, DOM size and a screenshot.
# Serve the packaged folder first, e.g. in WSL:
#
#   cd ~/verre-native-eval/nsh-web/.nsh/out/VerreEvalWeb && python3 -m http.server 8765
#
param(
    [string]$Url = 'http://localhost:8765/',
    [string]$Screenshot = "$env:TEMP\nsh-web-phone.png",
    [int]$Port = 9333
)
$ErrorActionPreference = 'Stop'
$edge = 'C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe'
$userData = Join-Path $env:TEMP 'verre-eval-edge'
$browser = Start-Process $edge -PassThru -ArgumentList @(
    '--headless=new', "--remote-debugging-port=$Port", "--user-data-dir=$userData",
    '--no-first-run', '--no-default-browser-check', 'about:blank')
try {
    $page = $null
    foreach ($try in 1..50) {
        Start-Sleep -Milliseconds 200
        try { $page = (Invoke-RestMethod "http://127.0.0.1:$Port/json/list") | Where-Object type -eq 'page' | Select-Object -First 1 } catch {}
        if ($page) { break }
    }
    $socket = [System.Net.WebSockets.ClientWebSocket]::new()
    $socket.ConnectAsync([Uri]$page.webSocketDebuggerUrl, [Threading.CancellationToken]::None).Wait()
    $script:id = 0
    function Send($Method, $Params = @{}) {
        $script:id++
        $bytes = [Text.Encoding]::UTF8.GetBytes((@{ id = $script:id; method = $Method; params = $Params } | ConvertTo-Json -Depth 8 -Compress))
        $socket.SendAsync([ArraySegment[byte]]::new($bytes), 'Text', $true, [Threading.CancellationToken]::None).Wait()
        while ($true) {
            $buffer = [byte[]]::new(1MB)
            $text = [IO.MemoryStream]::new()
            do {
                $result = $socket.ReceiveAsync([ArraySegment[byte]]::new($buffer), [Threading.CancellationToken]::None).Result
                $text.Write($buffer, 0, $result.Count)
            } until ($result.EndOfMessage)
            $message = [Text.Encoding]::UTF8.GetString($text.ToArray()) | ConvertFrom-Json
            if ($message.id -eq $script:id) { return $message.result }
        }
    }
    function Evaluate($Expression) { (Send 'Runtime.evaluate' @{ expression = $Expression; returnByValue = $true; awaitPromise = $true }).result.value }

    $null = Send 'Page.enable'
    $null = Send 'Performance.enable'
    $null = Send 'Emulation.setDeviceMetricsOverride' @{ width = 390; height = 844; deviceScaleFactor = 3; mobile = $true }
    $null = Send 'Emulation.setTouchEmulationEnabled' @{ enabled = $true }
    $null = Send 'Emulation.setUserAgentOverride' @{ userAgent = 'Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1' }
    $null = Send 'Page.navigate' @{ url = $Url }
    Start-Sleep -Seconds 12
    $report = Evaluate @'
(() => {
  const paint = Object.fromEntries(performance.getEntriesByType('paint').map(p => [p.name, Math.round(p.startTime)]));
  const transferred = performance.getEntriesByType('resource').reduce((n, r) => n + (r.encodedBodySize || 0), 0);
  const inputs = [...document.querySelectorAll('textarea, input')];
  return {
    paint, transferredBytes: transferred,
    domNodes: document.getElementsByTagName('*').length,
    textSample: document.body.innerText.includes('(m1999)'),
    composer: inputs.map(i => i.tagName + ':' + i.placeholder),
    userSelectOfText: getComputedStyle([...document.querySelectorAll('*')].find(e => e.childElementCount === 0 && e.textContent.includes('(m1999)')) || document.body).userSelect,
  };
})()
'@
    $metrics = (Send 'Performance.getMetrics').metrics
    $heap = ($metrics | Where-Object name -eq 'JSHeapUsedSize').value
    $report | Add-Member -NotePropertyName jsHeapUsedMB -NotePropertyValue ([math]::Round($heap / 1MB, 1))
    $shot = Send 'Page.captureScreenshot' @{ format = 'png' }
    [IO.File]::WriteAllBytes($Screenshot, [Convert]::FromBase64String($shot.data))
    $report | ConvertTo-Json -Depth 5
    "screenshot $Screenshot"
}
finally {
    Get-CimInstance Win32_Process -Filter "Name='msedge.exe'" |
        Where-Object { $_.CommandLine -like "*verre-eval-edge*" } |
        ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
}
