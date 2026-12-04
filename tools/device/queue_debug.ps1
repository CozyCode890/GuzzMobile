# Điều khiển hàng đợi thật (Stage 4, bản debug) qua adb: thêm tệp, Bắt đầu, Dừng, giết app, xem trạng thái.
#
#   .\tools\device\queue_debug.ps1 -Fake on                                   # Gemini giả, không gọi mạng
#   .\tools\device\queue_debug.ps1 -Add L1_20m.m4a -ChunkDelayMin 0.5 -Start -ScreenOff -Wait
#   .\tools\device\queue_debug.ps1 -Stop ; .\tools\device\queue_debug.ps1 -Start
#   .\tools\device\queue_debug.ps1 -Kill                                       # giết tiến trình (kill -9)
#   .\tools\device\queue_debug.ps1 -Status
#   .\tools\device\queue_debug.ps1 -Speakers hybrid -Model gemini-3.5-transcribe -Num 0 -SaveMap   # Stage 5
#   .\tools\device\queue_debug.ps1 -Speakers off
#   .\tools\device\queue_debug.ps1 -Preset speakers_around -SaveClean on      # Stage 7: preset âm thanh, lưu .sach.flac
#   .\tools\device\queue_debug.ps1 -Denoise off                               # tắt khử ồn (về đường của Stage 2)
#   .\tools\device\queue_debug.ps1 -SaveExtracted on -Track 1                  # Stage 8: lưu .am_thanh.flac của video, luồng 2
#   .\tools\device\queue_debug.ps1 -Server on -ServerUrl https://... -ServerTokenFile D:\GuzzMobileData\keys\modal-proxy.json
#                                                                             # Stage 11: bật server, URL, nạp token
#
# Tệp của -Add nằm sẵn trong files/input (adb push vào /sdcard/Android/data/<package>/files/input/) hoặc là đường dẫn
# tuyệt đối. Chưa chọn thư mục lưu SAF thì bản chép lời ra files/output/. -ChunkDelayMin: chờ giữa các đoạn (D67).
# Trạng thái: files/debug-queue/trang_thai.json. Log: files/logs/guzz.log.
param(
    [string]$Add,
    [double]$ChunkDelayMin = 0,
    [switch]$Start,
    [switch]$Stop,
    [switch]$Kill,
    [switch]$Clear,
    [switch]$Status,
    [switch]$ScreenOff,
    [ValidateSet('on', 'off')][string]$Fake,
    [ValidateSet('pyannote', 'gemini', 'hybrid', 'off')][string]$Speakers,
    [string]$Model,
    [int]$Num = -1,
    [switch]$SaveMap,
    [ValidateSet('near_lecturer', 'near_speaker', 'moving_lecturer', 'speakers_around')][string]$Preset,
    [ValidateSet('on', 'off')][string]$Denoise,
    [ValidateSet('on', 'off')][string]$SaveClean,
    [ValidateSet('on', 'off')][string]$SaveExtracted,
    [ValidateSet('auto', '0', '1', '2', '3')][string]$Track,
    [ValidateSet('on', 'off')][string]$Server,
    [string]$ServerUrl,
    # JSON của `modal workspace proxy-tokens create --json` (lấy Modal-Key.Modal-Secret) hoặc tệp một dòng token.
    [string]$ServerTokenFile,
    [switch]$Wait,
    [int]$TimeoutMin = 180
)

$ErrorActionPreference = 'Stop'
# adb in UTF-8: đọc đúng chữ có dấu trong trạng thái và log.
[Console]::OutputEncoding = [Text.Encoding]::UTF8
# GUZZ_PKG: gói khác (vd bản thử Rust io.github.cozycode890.guzz.rust); lớp receiver giữ nguyên tên.
$pkg = if ($env:GUZZ_PKG) { $env:GUZZ_PKG } else { 'io.github.cozycode890.guzz.debug' }
$files = "/sdcard/Android/data/$pkg/files"
$receiver = "$pkg/io.github.cozycode890.guzz.debug.QueueDebugReceiver"

function Send([string[]]$extra) {
    adb shell am broadcast -n $receiver @extra | Out-Null
    Start-Sleep -Milliseconds 800
}

function Reconnect {
    # Qua Wi-Fi adb hay rớt khi máy ngủ: connect lại nếu ANDROID_SERIAL là địa chỉ mạng.
    if ((adb get-state 2>$null) -ne 'device' -and $env:ANDROID_SERIAL -and $env:ANDROID_SERIAL.Contains(':')) {
        adb connect $env:ANDROID_SERIAL 2>&1 | Out-Null
    }
}

function Read-Status {
    Send @('--es', 'cmd', 'status')
    $text = adb shell cat "$files/debug-queue/trang_thai.json" 2>$null | Out-String
    if (-not $text.Trim()) { return $null }
    return $text | ConvertFrom-Json
}

function Show-Status($s) {
    if (-not $s) { Write-Host '(chưa có trạng thái)'; return }
    $q = $s.hang_doi
    Write-Host ("vòng chạy: {0} | cờ đang chạy: {1} | Gemini giả: {2} | PID {3}" -f $s.dang_chay_vong, $q.running, $s.gemini_gia, $s.pid)
    foreach ($i in $q.items) {
        $detail = if ($i.stage -eq 'nguoi_noi') { 'nhận diện người nói' }
                  elseif ($i.chunk) { "đoạn $($i.chunk)/$($i.chunkTotal) $($i.model)" }
                  elseif ($i.step) { $i.step } else { '' }
        $line = "  {0,-10} {1,5:P0} {2} {3}" -f $i.status, $i.progress, $i.displayName, $detail
        if ($i.error) { $line += " | LỖI: $($i.error)" }
        if ($i.outFile) { $line += " → $($i.outFile)" }
        Write-Host $line
    }
}

if ($Fake) { Send @('--es', 'cmd', 'fake', '--es', 'value', $Fake) }
if ($Speakers -or $Model -or $Num -ge 0) {
    $extra = @('--es', 'cmd', 'speakers', '--ez', 'save_map', $(if ($SaveMap) { 'true' } else { 'false' }))
    if ($Speakers) { $extra += @('--es', 'method', $Speakers) }
    if ($Model) { $extra += @('--es', 'model', $Model) }
    if ($Num -ge 0) { $extra += @('--ei', 'num', "$Num") }
    Send $extra
}
if ($Preset -or $Denoise -or $SaveClean -or $SaveExtracted -or $Track) {
    $extra = @('--es', 'cmd', 'audio')
    if ($Preset) { $extra += @('--es', 'preset', $Preset) }
    if ($Denoise) { $extra += @('--ez', 'denoise', $(if ($Denoise -eq 'on') { 'true' } else { 'false' })) }
    if ($SaveClean) { $extra += @('--ez', 'save_clean', $(if ($SaveClean -eq 'on') { 'true' } else { 'false' })) }
    if ($SaveExtracted) { $extra += @('--ez', 'save_extracted', $(if ($SaveExtracted -eq 'on') { 'true' } else { 'false' })) }
    if ($Track) { $extra += @('--es', 'track', $Track) }
    Send $extra
}
if ($Server -or $ServerUrl -or $ServerTokenFile) {
    $extra = @('--es', 'cmd', 'server')
    if ($Server) { $extra += @('--es', 'enabled', $Server) }
    if ($ServerUrl) { $extra += @('--es', 'url', $ServerUrl) }
    if ($ServerTokenFile) {
        # Token đi qua tệp tạm (adb push), không nằm trên dòng lệnh của máy; app đọc xong thì xoá.
        $raw = Get-Content -Raw -Encoding UTF8 $ServerTokenFile
        $token = try { $j = $raw | ConvertFrom-Json; "$($j.'Modal-Key').$($j.'Modal-Secret')" } catch { $raw.Trim() }
        $tmp = New-TemporaryFile
        try {
            [IO.File]::WriteAllText($tmp, $token)
            adb push $tmp "$files/server_token.txt" | Out-Null
        } finally {
            Remove-Item $tmp
        }
        $extra += @('--es', 'token_file', 'server_token.txt')
    }
    Send $extra
}
if ($Clear) { Send @('--es', 'cmd', 'clear') }
if ($Add) {
    # Lệnh chạy qua shell của máy: bọc tên tệp trong nháy đơn để dấu cách / ký tự đặc biệt không tách tham số.
    $quoted = "'" + ($Add -replace "'", "'\''") + "'"
    $delay = $ChunkDelayMin.ToString([Globalization.CultureInfo]::InvariantCulture)
    Send @('--es', 'cmd', 'add', '--es', 'path', $quoted, '--ef', 'delay_min', $delay)
}
if ($Start) {
    # Android 12+ chỉ cho receiver ở nền khởi động foreground service khi app đã được miễn tối ưu pin (D69):
    #   adb shell dumpsys deviceidle whitelist +io.github.cozycode890.guzz.debug
    Send @('--es', 'cmd', 'start')
}
if ($Stop) { Send @('--es', 'cmd', 'stop') }
if ($ScreenOff) {
    Start-Sleep -Seconds 2
    adb shell input keyevent KEYCODE_SLEEP | Out-Null
}
if ($Kill) {
    $procId = (adb shell pidof $pkg | Out-String).Trim()
    if ($procId) {
        # am kill không giết tiến trình đang có foreground service; app debug nên run-as được.
        adb shell run-as $pkg kill -9 $procId | Out-Null
        Write-Host "Đã giết PID $procId"
    } else {
        Write-Host 'App không chạy.'
    }
}
if ($Wait) {
    $t0 = Get-Date
    while ($true) {
        Start-Sleep -Seconds 30
        Reconnect
        $s = Read-Status
        if ($s) {
            $run = $s.hang_doi.items | Where-Object { $_.status -eq 'dang_chay' } | Select-Object -First 1
            if ($run) { Write-Host ("[{0:HH:mm:ss}] {1} {2:P0} {3}" -f (Get-Date), $run.displayName, $run.progress, $run.stage) }
            if (-not $s.dang_chay_vong) {
                # Cờ đang chạy còn bật mà không có vòng chạy: bị hệ thống dừng (onTimeout), chờ mở app để làm tiếp.
                if ($s.hang_doi.running) { Write-Host 'Hàng đợi tạm ngưng (hệ thống dừng), mở app để làm tiếp.' }
                break
            }
        }
        if (((Get-Date) - $t0).TotalMinutes -gt $TimeoutMin) { throw "Quá $TimeoutMin phút" }
    }
}
if ($Status -or $Wait -or (-not ($Add -or $Start -or $Stop -or $Kill -or $Clear -or $Fake -or $Preset -or $Denoise -or $SaveClean -or $SaveExtracted -or $Track))) {
    Show-Status (Read-Status)
}
