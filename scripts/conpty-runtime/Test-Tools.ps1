# SPDX-License-Identifier: GPL-3.0-only
# Pure contracts and bounded owned-process checks, also runnable on non-Windows.
Set-StrictMode -Version Latest
$ErrorActionPreference='Stop'
foreach ($name in @('Process.ps1','Verify.ps1','Prepare.ps1','Stage.ps1','Package.ps1','Test-Package.ps1','Test-DefaultRoute.ps1')) {
 $tokens=$null; $errors=$null
 [void][Management.Automation.Language.Parser]::ParseFile((Join-Path $PSScriptRoot $name),[ref]$tokens,[ref]$errors)
 if ($errors.Count -ne 0) { throw 'conpty_tools_parse' }
}
. (Join-Path $PSScriptRoot 'Process.ps1')
. (Join-Path $PSScriptRoot 'Verify.ps1')
$pin=Get-Content -LiteralPath (Join-Path $PSScriptRoot 'pin.json') -Raw | ConvertFrom-Json
[xml]$config=New-NugetConfig $pin.microsoft_author_certificates
Require ($config.configuration.config.add.value -ceq 'require') 'test_signature_require'
Require ($config.SelectNodes('/configuration/trustedSigners/author/certificate').Count -eq 2) 'test_author_count'
foreach ($certificate in $config.SelectNodes('/configuration/trustedSigners/author/certificate')) {
 Require ($certificate.allowUntrustedRoot -ceq 'false' -and $certificate.hashAlgorithm -ceq 'SHA256') 'test_author_chain'
}
foreach ($pins in @(@(),@('bad','pin'),@(('A'*64),('A'*64)),@(('A'*64),('B'*64),('C'*64)))) {
 $rejected=$false
 try { [void](New-NugetConfig $pins) } catch { $rejected=$true }
 Require $rejected 'test_invalid_author_pins'
}
Require (@(Get-NugetDiagnostics 'NU3034 NU3018 NU3034').Count -eq 2) 'test_diagnostic_codes'
$cms=[byte[]]@(0x30,3,2,1,1,0,0,0)
Require ([Convert]::ToHexString((Get-RuntimeCmsBytes $cms)) -ceq '3003020101') 'test_cms_zero_padding'
$cms[-1]=1
$paddingFailure=''
try { [void](Get-RuntimeCmsBytes $cms) } catch { $paddingFailure=$_.Exception.Message }
Require ($paddingFailure -ceq 'runtime_timestamp_pe_padding') 'test_cms_nonzero_padding'
# An expired self-signed certificate has no revocation URLs and needs no network.
$key=[Security.Cryptography.RSA]::Create(2048)
try {
 $request=[Security.Cryptography.X509Certificates.CertificateRequest]::new(
  'CN=ConPTY diagnostic fixture',$key,[Security.Cryptography.HashAlgorithmName]::SHA256,
  [Security.Cryptography.RSASignaturePadding]::Pkcs1)
 $now=[DateTimeOffset]::UtcNow
 $leaf=$request.CreateSelfSigned($now.AddDays(-2),$now.AddDays(-1))
 try {
  $failure=''
  try { Require-RuntimeOnlineChain $leaf 'x64/OpenConsole.exe' 'timestamp' '1.3.6.1.5.5.7.3.8' } catch { $failure=$_.Exception.Message }
  Require ($failure -cmatch '\Aruntime_online_chain;member=x64/OpenConsole\.exe;role=timestamp;status=[A-Za-z0-9, |]+;leaf_status=[A-Za-z0-9, |]*\z') 'test_online_chain_diagnostic'
 } finally { $leaf.Dispose() }
} finally { $key.Dispose() }
Require (Test-RuntimeTimestampExpiry 'timestamp' 'NotTimeValid' 'NotTimeValid' $true $true) 'test_timestamp_expired_leaf'
foreach ($case in @(
 @('signer','NotTimeValid','NotTimeValid',$true,$true),
 @('timestamp','NotTimeValid|Revoked','NotTimeValid',$true,$true),
 @('timestamp','NotTimeValid|OfflineRevocation','NotTimeValid',$true,$true),
 @('timestamp','NotTimeValid|RevocationStatusUnknown','NotTimeValid',$true,$true),
 @('timestamp','NotTimeValid|UntrustedRoot','NotTimeValid',$true,$true),
 @('timestamp','NotTimeValid|NotValidForUsage','NotTimeValid',$true,$true),
 @('timestamp','NotTimeValid','',$false,$true),
 @('timestamp','NotTimeValid','NotTimeValid',$false,$true),
 @('timestamp','NotTimeValid','NotTimeValid',$true,$false)
)) {
 Require (-not (Test-RuntimeTimestampExpiry @case)) 'test_timestamp_rejects_other_chain_errors'
}
$exe=(Get-Process -Id $PID).Path
$fixture=Join-Path ([IO.Path]::GetTempPath()) ('conpty-prepare-'+[guid]::NewGuid().ToString('N'))
[void][IO.Directory]::CreateDirectory($fixture)
try {
 foreach ($name in @('Prepare.ps1','Process.ps1')) {
  Copy-Item -LiteralPath (Join-Path $PSScriptRoot $name) -Destination $fixture
 }
 foreach ($case in @(
  @('throw [IO.IOException]::new("localized detail C:\\fixture-private\\certificate")','runtime_unexpected_verifier'),
  @('Require $false ''runtime_timestamp_decode''','runtime_timestamp_decode')
 )) {
  [IO.File]::WriteAllText((Join-Path $fixture 'Verify.ps1'),$case[0])
  $result=Owned-Run $exe @('-NoLogo','-NoProfile','-NonInteractive','-File',(Join-Path $fixture 'Prepare.ps1'),'-Destination',(Join-Path $fixture 'output')) $fixture 15 4096
  Require ($result.Code -eq 1 -and $result.Out -ceq '' -and $result.Err.Trim() -ceq $case[1]) 'test_prepare_diagnostic_output'
 }
} finally { Remove-Item -LiteralPath $fixture -Recurse -Force }
$result=Owned-Run $exe @('-NoLogo','-NoProfile','-NonInteractive','-Command','[Console]::Out.Write("owned"); [Console]::Error.Write("error"); exit 7') $PSScriptRoot 15 1024
Require ($result.Code -eq 7 -and $result.Out -ceq 'owned' -and $result.Err -ceq 'error') 'test_owned_streams'
foreach ($script in @('[Console]::Write("x"*2048)','Start-Sleep -Seconds 10')) {
 $rejected=$false
 try { [void](Owned-Run $exe @('-NoLogo','-NoProfile','-Command',$script) $PSScriptRoot 1 1024) } catch { $rejected=$_.Exception.Message -cin @('output_cap','external_watchdog') }
 Require $rejected 'test_owned_bounds'
}
$savedEncoding=[Console]::OutputEncoding
try {
 [Console]::OutputEncoding=[Text.UTF8Encoding]::new($false)
 $payload=[byte[]]@(0,65,195,169,228,184,173,128,255,192,175,10)
 $script='$bytes=[byte[]]@(0,65,195,169,228,184,173,128,255,192,175,10); $stream=[Console]::OpenStandardOutput(); $stream.Write($bytes,0,$bytes.Length); $stream.Flush()'
 $result=Owned-Run $exe @('-NoLogo','-NoProfile','-NonInteractive','-Command',$script) $PSScriptRoot 15 1024 ([Text.Encoding]::Latin1)
 Require ($result.Code -eq 0) 'test_binary_child'
 $actual=[Text.Encoding]::Latin1.GetBytes($result.Out)
 Require ([Convert]::ToHexString($actual) -ceq [Convert]::ToHexString($payload)) 'test_lossless_binary_roundtrip'
 $path=Join-Path ([IO.Path]::GetTempPath()) ('conpty-byte-roundtrip-'+[guid]::NewGuid().ToString('N'))
 try {
  [IO.File]::WriteAllBytes($path,$actual)
  Require ([Convert]::ToHexString([IO.File]::ReadAllBytes($path)) -ceq [Convert]::ToHexString($payload)) 'test_lossless_file_roundtrip'
 } finally { if (Test-Path -LiteralPath $path) { Remove-Item -LiteralPath $path -Force } }
 $baseline=Get-Content -LiteralPath (Join-Path $PSScriptRoot 'Test-DefaultRoute.ps1') -Raw
 Require ($baseline.Contains('131072 ([Text.Encoding]::Latin1)') -and $baseline.Contains('[Text.Encoding]::Latin1.GetBytes($baseline.Out)') -and $baseline.Contains('[IO.File]::WriteAllBytes($source,$baselineBytes)')) 'test_baseline_lossless_contract'
 Write-Output 'conpty_lossless_baseline=pass;non_ascii=true;invalid_utf8=true;nul=true;file_bytes=true'
} finally { [Console]::OutputEncoding=$savedEncoding }
Write-Output 'conpty_tools=pass;parse=7;author_policy=true;streams=true;bounds=true'
