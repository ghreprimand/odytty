# SPDX-License-Identifier: GPL-3.0-only
# Loaded by the bounded runner. Never executes package content.
function Get-NugetDiagnostics([string]$Output) {
 return @([regex]::Matches($Output,'\bNU30\d\d\b') | ForEach-Object { $_.Value } | Sort-Object -Unique)
}
# Require-mode trust and CLI fingerprints are independent verifier inputs.
# Only the manifest-bound published author certificates identify this supplier.
function New-NugetConfig([string[]]$Fingerprints) {
 Require ($null -ne $Fingerprints -and $Fingerprints.Count -eq 2) 'runtime_nuget_signature'
 Require ($Fingerprints[0] -cne $Fingerprints[1]) 'runtime_nuget_signature'
 $certificates=foreach ($fingerprint in $Fingerprints) {
  Require ($fingerprint -cmatch '\A[A-F0-9]{64}\z') 'runtime_nuget_signature'
  '<certificate fingerprint="'+$fingerprint+'" hashAlgorithm="SHA256" allowUntrustedRoot="false" />'
 }
 return '<configuration><packageSources><clear /></packageSources><config><add key="signatureValidationMode" value="require" /></config><trustedSigners><author name="microsoft">'+[string]::Join('',$certificates)+'</author></trustedSigners></configuration>'
}
function Get-NugetTrustFailure([string]$Output) {
 if ($Output -notmatch '\bNU3034\b') { return 'unclassified' }
 if ($Output -match 'no trusted signers were specified') { return 'missing_trusted_signers' }
 if ($Output -match 'not match' -and $Output -match 'fingerprint') { return 'signer_mismatch' }
 return 'unclassified'
}
function Get-RuntimeCmsBytes([byte[]]$Bytes) {
 $reader=[System.Formats.Asn1.AsnReader]::new(
  [ReadOnlyMemory[byte]]::new($Bytes),[System.Formats.Asn1.AsnEncodingRules]::DER)
 $outer=$reader.ReadEncodedValue()
 $padding=$Bytes.Length-$outer.Length
 Require ($padding -lt 8) 'runtime_timestamp_pe_padding'
 for ($i=$outer.Length; $i -lt $Bytes.Length; $i++) {
  Require ($Bytes[$i] -eq 0) 'runtime_timestamp_pe_padding'
 }
 return ,$outer.ToArray()
}
function Get-RuntimeTimestampUtc([byte[]]$Bytes,[int]$Pe,$Signature) {
 # The pinned PE32+ files carry one embedded WIN_CERTIFICATE at the end.
 Require ($Signature.SignatureType -eq 'Authenticode') 'runtime_timestamp_not_embedded'
 $optional=$Pe+24
 $optionalSize=[BitConverter]::ToUInt16($Bytes,$Pe+20)
 Require ($optionalSize -ge 152 -and $optionalSize -le $Bytes.Length-$optional -and
  [BitConverter]::ToUInt16($Bytes,$optional) -eq 0x20b -and
  [BitConverter]::ToUInt32($Bytes,$optional+108) -ge 5) 'runtime_timestamp_pe_directory'
 $offset=[long][BitConverter]::ToUInt32($Bytes,$optional+144)
 $size=[long][BitConverter]::ToUInt32($Bytes,$optional+148)
 Require ($size -gt 8 -and $size -le 65536 -and $offset % 8 -eq 0 -and
  $offset -ge $optional+$optionalSize -and $offset -eq $Bytes.Length-$size) 'runtime_timestamp_pe_bounds'
 Require ([BitConverter]::ToUInt32($Bytes,$offset) -eq $size -and
  [BitConverter]::ToUInt16($Bytes,$offset+4) -eq 0x200 -and
  [BitConverter]::ToUInt16($Bytes,$offset+6) -eq 2) 'runtime_timestamp_pe_certificate'

 Add-Type -AssemblyName System.Security.Cryptography.Pkcs
 $cms=[Security.Cryptography.Pkcs.SignedCms]::new()
 $cms.Decode((Get-RuntimeCmsBytes ([byte[]]$Bytes[($offset+8)..($offset+$size-1)])))
 Require ($cms.SignerInfos.Count -eq 1) 'runtime_timestamp_signer_count'
 $signer=$cms.SignerInfos[0]
 Require ($null -ne $signer.Certificate -and
  [Convert]::ToHexString($signer.Certificate.RawData) -ceq [Convert]::ToHexString($Signature.SignerCertificate.RawData)) 'runtime_timestamp_signer_identity'
 $cms.CheckSignature($true)
 $attributes=$signer.UnsignedAttributes
 Require ($attributes.Count -eq 1 -and $attributes[0].Oid.Value -eq '1.3.6.1.4.1.311.3.3.1' -and
  $attributes[0].Values.Count -eq 1) 'runtime_timestamp_attribute'
 $encoded=$attributes[0].Values[0].RawData
 $token=$null; $consumed=0
 Require ([Security.Cryptography.Pkcs.Rfc3161TimestampToken]::TryDecode([ReadOnlyMemory[byte]]::new($encoded),[ref]$token,[ref]$consumed) -and
  $consumed -eq $encoded.Length) 'runtime_timestamp_decode'
 $timestampSigner=$null
 Require ($token.VerifySignatureForSignerInfo($signer,[ref]$timestampSigner) -and $null -ne $timestampSigner -and
  [Convert]::ToHexString($timestampSigner.RawData) -ceq [Convert]::ToHexString($Signature.TimeStamperCertificate.RawData)) 'runtime_timestamp_binding'
 $time=$token.TokenInfo.Timestamp.UtcDateTime
 foreach ($certificate in @($Signature.SignerCertificate,$Signature.TimeStamperCertificate)) {
  Require ($time -ge $certificate.NotBefore.ToUniversalTime() -and
   $time -le $certificate.NotAfter.ToUniversalTime()) 'runtime_timestamp_validity'
 }
 Require ($time -le [DateTime]::UtcNow) 'runtime_timestamp_future'
 return $time
}
function Test-RuntimeTimestampExpiry(
 [string]$Role,[string]$Status,[string]$LeafStatus,[bool]$IssuersValid,[bool]$LeafExpired
) {
 return ($Role -ceq 'timestamp' -and $Status -ceq 'NotTimeValid' -and
  $LeafStatus -ceq 'NotTimeValid' -and $IssuersValid -and $LeafExpired)
}
function Require-RuntimeOnlineChain(
 [Security.Cryptography.X509Certificates.X509Certificate2]$Certificate,
 [string]$Member,[string]$Role,[string]$ApplicationPolicy,[scriptblock]$ReadTimestamp
) {
 $chain=[Security.Cryptography.X509Certificates.X509Chain]::new()
 try {
  $chain.ChainPolicy.RevocationMode='Online'; $chain.ChainPolicy.RevocationFlag='ExcludeRoot'
  $chain.ChainPolicy.UrlRetrievalTimeout=[TimeSpan]::FromSeconds(15)
  [void]$chain.ChainPolicy.ApplicationPolicy.Add([Security.Cryptography.Oid]::new($ApplicationPolicy))
  if (-not $chain.Build($Certificate)) {
   # Use enum names only. Localized status text can contain certificate or system details.
   $status=($chain.ChainStatus | ForEach-Object { $_.Status }) -join '|'
   $leafStatus=if ($chain.ChainElements.Count -gt 0) {
    ($chain.ChainElements[0].ChainElementStatus | ForEach-Object { $_.Status }) -join '|'
   } else { '' }
   # Keep the current online revocation and trust result. Only an expired
   # timestamp leaf may proceed to a second, historical chain validation.
   $issuersValid=$chain.ChainElements.Count -gt 1
   for ($i=1; $i -lt $chain.ChainElements.Count; $i++) {
    if ($chain.ChainElements[$i].ChainElementStatus.Count -ne 0) { $issuersValid=$false }
   }
   $expired=$Certificate.NotAfter.ToUniversalTime() -lt [DateTime]::UtcNow
   Require ($null -ne $ReadTimestamp -and (Test-RuntimeTimestampExpiry $Role $status $leafStatus $issuersValid $expired)) (
    'runtime_online_chain;member={0};role={1};status={2};leaf_status={3}' -f $Member,$Role,$status,$leafStatus)
   $chain.ChainPolicy.VerificationTime=(& $ReadTimestamp)
   Require ($chain.Build($Certificate)) ('runtime_timestamp_historical_chain;member='+$Member)
  }
 } finally { $chain.Dispose() }
}
function Prepare-Runtime([string]$Destination,[string]$Work,[string]$Dotnet) {
 Require ($IsWindows) 'runtime_requires_windows'
 $pin=Get-Content -LiteralPath (Join-Path $PSScriptRoot 'pin.json') -Raw | ConvertFrom-Json
 $archive=Join-Path $Work 'runtime.nupkg'
 $client=[Net.Http.HttpClient]::new(); $client.Timeout=[TimeSpan]::FromSeconds(45)
 try {
  $response=$client.GetAsync($pin.url,[Net.Http.HttpCompletionOption]::ResponseHeadersRead).GetAwaiter().GetResult()
  try {
   Require $response.IsSuccessStatusCode 'runtime_download_status'
   $inputStream=$response.Content.ReadAsStreamAsync().GetAwaiter().GetResult()
   $outputStream=[IO.File]::Create($archive)
   try {
    $buffer=[byte[]]::new(16384); $total=0; $clock=[Diagnostics.Stopwatch]::StartNew()
    while (($n=$inputStream.ReadAsync($buffer,0,$buffer.Length).WaitAsync([TimeSpan]::FromSeconds(10)).GetAwaiter().GetResult()) -ne 0) {
     $total+=$n
     Require ($total -le $pin.size -and $clock.Elapsed.TotalSeconds -lt 45) 'runtime_download_bound'
     $outputStream.Write($buffer,0,$n)
    }
    Require ($total -eq $pin.size) 'runtime_download_size'
   } finally { $outputStream.Dispose(); $inputStream.Dispose() }
  } finally { $response.Dispose() }
 } finally { $client.Dispose() }
 $digest=[Convert]::ToBase64String([Security.Cryptography.SHA512]::HashData([IO.File]::ReadAllBytes($archive)))
 Require ($digest -ceq $pin.sha512_base64) 'runtime_archive_hash'
 $config=Join-Path $Work 'NuGet.Config'
 [IO.File]::WriteAllText($config,(New-NugetConfig $pin.microsoft_author_certificates))
 # Supported NuGet verifier validates ZIP integrity, signatures, chains and timestamps.
 # Fingerprints come from Microsoft's published certificate transition notice.
 $arguments=@('nuget','verify',$archive,'--all','--verbosity','detailed','--configfile',$config)
 foreach ($fingerprint in $pin.microsoft_author_certificates) { $arguments+=@('--certificate-fingerprint',$fingerprint) }
 $env:NUGET_CERT_REVOCATION_MODE='online'
 $verify=Owned-Run $Dotnet $arguments $Work 120 65536
 [IO.File]::WriteAllText((Join-Path $Work 'nuget-verification.log'),$verify.Out+$verify.Err)
 foreach ($code in @(Get-NugetDiagnostics ($verify.Out+$verify.Err))) { Write-Output ('runtime_nuget_diagnostic='+$code) }
 if (($verify.Out+$verify.Err) -match '\bNU3034\b') { Write-Output ('runtime_nuget_trust_failure='+(Get-NugetTrustFailure ($verify.Out+$verify.Err))) }
 Require ($verify.Code -eq 0 -and $verify.Out -notmatch '\bNU30\d\d\b' -and $verify.Err -notmatch '\bNU30\d\d\b') 'runtime_nuget_signature'
 Write-Output 'runtime_nuget_signature=verified;revocation=online;publisher=published_microsoft_fingerprint'
 $zip=[IO.Compression.ZipFile]::OpenRead($archive)
 try {
  Require ($zip.Entries.Count -eq $pin.members.Count -and $zip.Entries.Count -le 32) 'runtime_member_count'
  $seen=[Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
  $expanded=0
  foreach ($entry in $zip.Entries) {
   Require ($seen.Add($entry.FullName)) 'runtime_duplicate_member'
   $known=@($pin.members | Where-Object { $_.name -ceq $entry.FullName })
   Require ($known.Count -eq 1 -and $entry.Length -eq $known[0].size) 'runtime_member_identity'
   $expanded+=$entry.Length; Require ($expanded -le 20000000) 'runtime_expanded_cap'
   $stream=$entry.Open(); $memory=[IO.MemoryStream]::new()
   try { $bytes=[byte[]]::new([int]$entry.Length); $stream.ReadExactly($bytes,0,$bytes.Length); Require ($stream.ReadByte() -eq -1) 'runtime_member_bound' } finally { $memory.Dispose(); $stream.Dispose() }
   Require ([Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($bytes)).ToLowerInvariant() -ceq $known[0].sha256) 'runtime_member_hash'
   $relative=switch -CaseSensitive ($entry.FullName) {
    'runtimes/win-x64/native/conpty.dll' {'conpty.dll'}
    'build/native/runtimes/x64/OpenConsole.exe' {'x64/OpenConsole.exe'}
    'build/native/runtimes/arm64/OpenConsole.exe' {'arm64/OpenConsole.exe'}
    default {$null}
   }
   if ($null -ne $relative) {
    $path=Join-Path $Destination $relative
    [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($path))
    [IO.File]::WriteAllBytes($path,$bytes)
    Require ($bytes.Length -ge 256 -and $bytes[0] -eq 77 -and $bytes[1] -eq 90) 'runtime_dos_header'
    $pe=[BitConverter]::ToInt32($bytes,60)
    Require ($pe -ge 64 -and $pe -le $bytes.Length-26 -and [BitConverter]::ToUInt32($bytes,$pe) -eq 17744) 'runtime_pe_header'
    $machine=[BitConverter]::ToUInt16($bytes,$pe+4)
    $expected=if ($relative -ceq 'arm64/OpenConsole.exe') {0xaa64} else {0x8664}
    Require ($machine -eq $expected) 'runtime_pe_architecture'
    $signature=Get-AuthenticodeSignature -LiteralPath $path
    Require ($signature.Status -eq 'Valid' -and $null -ne $signature.SignerCertificate -and $null -ne $signature.TimeStamperCertificate) 'runtime_authenticode'
    Require ($signature.SignerCertificate.Subject -match '(?:^|,\s*)O=Microsoft Corporation(?:,|$)') 'runtime_pe_publisher'
    Require-RuntimeOnlineChain $signature.SignerCertificate $relative 'signer' '1.3.6.1.5.5.7.3.3'
    Require-RuntimeOnlineChain $signature.TimeStamperCertificate $relative 'timestamp' '1.3.6.1.5.5.7.3.8' {
     Get-RuntimeTimestampUtc $bytes $pe $signature
    }
    $certHash=[Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($signature.SignerCertificate.RawData)).ToLowerInvariant()
    $timestampHash=[Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($signature.TimeStamperCertificate.RawData)).ToLowerInvariant()
    $version=[Diagnostics.FileVersionInfo]::GetVersionInfo($path)
    Write-Output ('runtime_member='+$relative+';sha256='+$known[0].sha256+';authenticode=valid;online_chain=valid;signer_sha256='+$certHash+';timestamp_signer_sha256='+$timestampHash)
    Write-Output ('runtime_file_version={0}.{1}.{2}.{3}' -f $version.FileMajorPart,$version.FileMinorPart,$version.FileBuildPart,$version.FilePrivatePart)
   }
  }
 } finally { $zip.Dispose() }
 Write-Output 'runtime_verification=complete;candidate_execution=not_started'
}
