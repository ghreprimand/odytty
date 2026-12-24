# SPDX-License-Identifier: GPL-3.0-only
# Exercise the candidate public spawn route end to end against bundled ConPTY.
Set-StrictMode -Version Latest
$ErrorActionPreference='Stop'
. (Join-Path $PSScriptRoot 'Process.ps1')
$repository=[IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
$cargo=Resolve-Application 'cargo' 'cargo.exe'
$arguments=@('test','--locked','--test','conpty_graphics_transport','default_public_spawn_delivers_fixed_sixel_and_core_state','--','--exact','--show-output','--test-threads=1')
$result=Owned-Run $cargo.Path $arguments $repository 900 65536
Require ($result.Code -eq 0 -and ($result.Out+$result.Err).Contains('1 passed; 0 failed')) 'candidate_default_route_pass'
Write-Output 'conpty_default_route=pass;tests=1;exact_dcs=true;core_image=true;core_cursor=true;eof=true'
