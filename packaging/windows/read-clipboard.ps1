# Read-only Win32 API inspection; no clipboard clear/set or network calls.
[CmdletBinding()]
param([string] $OutFile, [string] $ExpectedPayload, [switch] $IncludeContent, [switch] $ExpectTable)
$ErrorActionPreference = 'Stop'
if (-not $IsWindows) { throw 'This script requires PowerShell 7 on Windows.' }
if (-not ('NanoPDFClipboardReadback' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Threading;
public static class NanoPDFClipboardReadback {
    [DllImport("user32.dll", SetLastError=true)] static extern bool OpenClipboard(IntPtr owner);
    [DllImport("user32.dll", SetLastError=true)] static extern bool CloseClipboard();
    [DllImport("user32.dll")] static extern bool IsClipboardFormatAvailable(uint format);
    [DllImport("user32.dll", SetLastError=true)] static extern IntPtr GetClipboardData(uint format);
    [DllImport("user32.dll", CharSet=CharSet.Unicode, SetLastError=true)] static extern uint RegisterClipboardFormat(string name);
    [DllImport("kernel32.dll", SetLastError=true)] static extern UIntPtr GlobalSize(IntPtr memory);
    [DllImport("kernel32.dll", SetLastError=true)] static extern IntPtr GlobalLock(IntPtr memory);
    [DllImport("kernel32.dll", SetLastError=true)] static extern bool GlobalUnlock(IntPtr memory);
    public static Dictionary<string, byte[]> Read() {
        var ids = new Dictionary<string,uint> { {"CF_UNICODETEXT",13}, {"CF_TEXT",1} };
        foreach (string name in new [] {"HTML Format", "Rich Text Format", "text/tab-separated-values"}) {
            uint id = RegisterClipboardFormat(name);
            if (id == 0) throw new Win32Exception(Marshal.GetLastWin32Error(), "RegisterClipboardFormat: " + name);
            ids.Add(name,id);
        }
        bool opened = false;
        for (int attempt=0; attempt<20; attempt++) {
            if (OpenClipboard(IntPtr.Zero)) { opened=true; break; }
            Thread.Sleep(50);
        }
        if (!opened) throw new Win32Exception(Marshal.GetLastWin32Error(), "OpenClipboard: close other clipboard tools and retry");
        try {
            var result = new Dictionary<string, byte[]>();
            foreach (var entry in ids) {
                if (!IsClipboardFormatAvailable(entry.Value)) continue;
                IntPtr memory=GetClipboardData(entry.Value);
                if (memory == IntPtr.Zero) throw new Win32Exception(Marshal.GetLastWin32Error(), "GetClipboardData: " + entry.Key);
                ulong size=GlobalSize(memory).ToUInt64();
                if (size == 0 || size > 16UL*1024*1024) throw new InvalidOperationException("Invalid/over-limit clipboard allocation: " + entry.Key);
                IntPtr pointer=GlobalLock(memory);
                if (pointer == IntPtr.Zero) throw new Win32Exception(Marshal.GetLastWin32Error(), "GlobalLock: " + entry.Key);
                try {
                    byte[] bytes=new byte[(int)size];
                    Marshal.Copy(pointer,bytes,0,bytes.Length);
                    result.Add(entry.Key,bytes);
                } finally { GlobalUnlock(memory); }
            }
            return result;
        } finally { CloseClipboard(); }
    }
}
'@
}
# Validate options before opening the clipboard. The reference is supplied independently.
. (Join-Path $PSScriptRoot 'clipboard-validation.ps1')
$expected = $null
if ($ExpectTable -and -not $ExpectedPayload) { throw '-ExpectTable requires -ExpectedPayload.' }
if ($ExpectedPayload) {
    $reference = Get-Item -LiteralPath $ExpectedPayload
    if ($reference.PSIsContainer -or $reference.Length -gt 64MB) { throw 'Expected payload must be a JSON file of at most 64 MiB.' }
    $expected = Get-Content -LiteralPath $ExpectedPayload -Raw -Encoding utf8 | ConvertFrom-Json -AsHashtable
    if ($expected -isnot [System.Collections.IDictionary]) { throw 'Expected payload must be a JSON object.' }
}
$data = [NanoPDFClipboardReadback]::Read()
$report = Test-NanoPDFClipboardData -Data $data -Expected $expected -ExpectTable:$ExpectTable -IncludeContent:$IncludeContent
$report.timestamp = [DateTimeOffset]::Now.ToString('o')
if ($ExpectedPayload) {
    $report.reference_sha256 = (Get-FileHash -LiteralPath $ExpectedPayload -Algorithm SHA256).Hash.ToLowerInvariant()
}
$json = $report | ConvertTo-Json -Depth 8
if ($OutFile) {
    # CreateNew also refuses a file created after the existence check; never truncate evidence.
    $stream = [IO.File]::Open($OutFile, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
    try {
        $bytes = [Text.UTF8Encoding]::new($false).GetBytes($json + [Environment]::NewLine)
        $stream.Write($bytes, 0, $bytes.Length)
    } finally { $stream.Dispose() }
}
$json
