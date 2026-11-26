#Requires -RunAsAdministrator
<#
.SYNOPSIS
  Opens Motus's two TCP ports to the local subnet, for one program, and nothing else.

.DESCRIPTION
  Makes two inbound Windows Firewall rules for the program given with -Program:
    - TCP 47331, the port a running Motus node listens on for its peers,
    - TCP 47332, the pairing port that `motus pair listen` opens for a few minutes.
  Each rule applies to that program only, to remote addresses on the local subnet only
  (LocalSubnet), with edge traversal blocked, and to the Private and Domain profiles only (never
  Public). Both rules belong to one fixed group, so -Remove deletes exactly the rules this script
  made and no others.

  Motus itself also drops, before reading a byte, any source address outside the private
  (10/8, 172.16/12, 192.168/16) and link-local ranges; this is the firewall half of the same
  decision. Address filters cannot tell a VPN or a virtual adapter that uses private addresses
  from the local network: the pinned certificate is the control, and this is a second layer.

  The script changes nothing without -Program (or -Remove), supports -WhatIf, prints each rule it
  creates or removes, and never calls exit: it runs in the caller's console.

.PARAMETER Program
  The full path of motus.exe. Required unless -Remove is used.

.PARAMETER Remove
  Delete the rules of the Motus group (and only those) instead of creating them.

.EXAMPLE
  powershell -NoProfile -ExecutionPolicy Bypass -File .\firewall.ps1 -Program C:\tools\motus.exe -WhatIf

.EXAMPLE
  powershell -NoProfile -ExecutionPolicy Bypass -File .\firewall.ps1 -Program C:\tools\motus.exe

.EXAMPLE
  powershell -NoProfile -ExecutionPolicy Bypass -File .\firewall.ps1 -Remove
#>
[CmdletBinding(SupportsShouldProcess, DefaultParameterSetName = 'Add')]
param(
    [Parameter(Mandatory, ParameterSetName = 'Add')]
    [ValidateNotNullOrEmpty()]
    [string]$Program,

    [Parameter(Mandatory, ParameterSetName = 'Remove')]
    [switch]$Remove
)

$ErrorActionPreference = 'Stop'

# The fixed group every rule of this script carries; -Remove matches on it and on the rule names below.
$Group = 'Motus link'

# Name, display name, port. The names are fixed, so running the script twice finds its own rules.
$Rules = @(
    @{ Name = 'Motus link (node, TCP 47331)';    Port = '47331' },
    @{ Name = 'Motus link (pairing, TCP 47332)'; Port = '47332' }
)

if ($Remove) {
    # Only the two rules this script makes: of the group AND with one of its fixed names. A rule
    # someone else put in a group of the same name is left alone.
    $names = @($Rules | ForEach-Object { $_.Name })
    $found = @(Get-NetFirewallRule -Group $Group -ErrorAction SilentlyContinue |
        Where-Object { $names -contains $_.Name })
    if ($found.Count -eq 0) {
        Write-Host "No rule of this script exists in the group '$Group'; nothing to remove."
        return
    }
    foreach ($rule in $found) {
        if ($PSCmdlet.ShouldProcess("$($rule.DisplayName) [$($rule.Name)]", 'remove')) {
            Remove-NetFirewallRule -Name $rule.Name
            Write-Host "Removed: $($rule.DisplayName)"
        }
    }
    return
}

# The program must be a real file with an absolute path: a rule for a relative or missing path
# would silently match nothing.
if (-not [System.IO.Path]::IsPathRooted($Program)) {
    throw "-Program must be the full path of motus.exe, not '$Program'. Nothing was changed."
}
if (-not (Test-Path -LiteralPath $Program -PathType Leaf)) {
    throw "-Program '$Program' is not a file. Nothing was changed."
}
$Program = (Resolve-Path -LiteralPath $Program).ProviderPath

foreach ($spec in $Rules) {
    $existing = @(Get-NetFirewallRule -Name $spec.Name -ErrorAction SilentlyContinue)
    if ($existing.Count -gt 0) {
        # Only a rule of this group is ever replaced; a rule that merely has the same name is not
        # touched.
        if ("$($existing[0].Group)" -ne $Group) {
            throw "A rule named '$($spec.Name)' exists and is not in the group '$Group'; it was left as it is."
        }
        if ($PSCmdlet.ShouldProcess($spec.Name, 'replace')) {
            Remove-NetFirewallRule -Name $spec.Name
        }
    }
    if ($PSCmdlet.ShouldProcess($spec.Name, "allow inbound TCP $($spec.Port) for $Program from LocalSubnet")) {
        New-NetFirewallRule `
            -Name $spec.Name `
            -DisplayName $spec.Name `
            -Group $Group `
            -Direction Inbound `
            -Action Allow `
            -Protocol TCP `
            -LocalPort $spec.Port `
            -Program $Program `
            -RemoteAddress LocalSubnet `
            -EdgeTraversalPolicy Block `
            -Profile Private, Domain | Out-Null
        Write-Host "Created: $($spec.Name)  program=$Program remoteaddress=LocalSubnet profile=Private,Domain edge=Block"
    }
}

Write-Host 'firewall.ps1: done.'
