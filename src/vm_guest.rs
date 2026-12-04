//! What a program running in the test VM needs from the host (`docs/designs/observable-evidence.md`,
//! slice A6): the platform key and the address of the one proxy that reaches the platform. Planchet
//! gives both through the VM's guestinfo (`planchet run --ai-key --ai-proxy-port`); nothing here
//! prints a key or its ciphertext. Built for tests and for the `fixtures` feature only.

/// Where VMware Tools' command program is in a guest.
const VMTOOLSD: &str = r"C:\Program Files\VMware\VMware Tools\vmtoolsd.exe";

/// The proxy the host wrote to `guestinfo.motus_ai_proxy` (`http://<host>:<port>`), for
/// `MOTUS_AI_PROXY`; none when the host wrote none or VMware Tools is not there.
pub fn proxy_from_the_host() -> Option<String> {
    let out = std::process::Command::new(VMTOOLSD).args(["--cmd", "info-get guestinfo.motus_ai_proxy"]).output().ok()?;
    let value = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (out.status.success() && value.starts_with("http://")).then_some(value)
}

/// In a test VM whose MOTUS_HOME holds no key: asks the host for it through the VM's guestinfo.
/// The guest publishes a public key made here; the host answers with the key encrypted to it;
/// it is decrypted in memory and written sealed for this user. Only the ciphertext crosses.
pub fn key_from_the_host(home: &std::path::Path, proxy: Option<&str>) {
    use std::io::Write;
    const SCRIPT: &str = r#"
Add-Type -AssemblyName System.Security
$tools = 'C:\Program Files\VMware\VMware Tools\vmtoolsd.exe'
function Reach($h, $p) { $c = New-Object Net.Sockets.TcpClient; try { $c.ConnectAsync($h, $p).Wait(3000) -and $c.Connected } catch { $false } finally { $c.Close() } }
function Put($name, $value) { & $tools --cmd "info-set guestinfo.$name $value" 2>&1 | Out-Null }
function Get($name) { (& $tools --cmd "info-get guestinfo.$name" 2>$null | Out-String).Trim() }
$proxy = [Uri]$env:MOTUS_AI_PROXY
Write-Output "KEY reach: proxy $($proxy.Host):$($proxy.Port) $(Reach $proxy.Host $proxy.Port); internet 1.1.1.1:443 direct $(Reach '1.1.1.1' 443); host file sharing :445 $(Reach $proxy.Host 445); host RDP :3389 $(Reach $proxy.Host 3389)"
$named = try { [Net.Dns]::GetHostAddresses('ai.inovacc.dev').Count -gt 0 } catch { $false }
Write-Output "KEY reach: a name resolved by DNS $named"
$rsa = New-Object System.Security.Cryptography.RSACryptoServiceProvider 2048
$pub = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($rsa.ToXmlString($false)))
$pieces = [int][Math]::Ceiling($pub.Length / 100)
for ($i = 0; $i -lt $pieces; $i++) { Put "motus_pub_$i" $pub.Substring($i * 100, [Math]::Min(100, $pub.Length - $i * 100)) }
Put 'motus_pub_n' "$pieces"
Write-Output "KEY public half published in $pieces pieces, $($pub.Length) characters"
$count = 0
for ($i = 0; $i -lt 50 -and $count -lt 1; $i++) { Start-Sleep -Seconds 2; $count = [int]('0' + ((Get 'motus_aik_n') -replace '\D', '')) }
if ($count -lt 1) { Write-Output 'KEY no answer from the host'; exit 3 }
$enc = -join (0..($count - 1) | ForEach-Object { Get "motus_aik_$_" })
$plain = $rsa.Decrypt([Convert]::FromBase64String($enc), $true)
$sealed = [Security.Cryptography.ProtectedData]::Protect($plain, [Text.Encoding]::ASCII.GetBytes($env:MOTUS_KEY_ENTROPY), 'CurrentUser')
[Array]::Clear($plain, 0, $plain.Length)
[IO.File]::WriteAllBytes($env:MOTUS_KEY_OUT, $sealed)
Put 'motus_aik_n' '0'
0..($count - 1) | ForEach-Object { Put "motus_aik_$_" '-' }
Write-Output "KEY sealed for this user, $($sealed.Length) bytes"

"#;
    let child = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", "-"])
        .env("MOTUS_KEY_OUT", home.join("ai_key.dpapi"))
        .env("MOTUS_AI_PROXY", proxy.unwrap_or_default())
        .env("MOTUS_KEY_ENTROPY", std::str::from_utf8(crate::app::AI_KEY_ENTROPY).expect("the seal's words are text"))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn();
    let Ok(mut child) = child else {
        println!("KEY PowerShell did not start");
        return;
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(SCRIPT.as_bytes());
    }
    match child.wait_with_output() {
        Ok(out) => {
            for line in String::from_utf8_lossy(&out.stdout).lines().filter(|line| line.starts_with("KEY ")) {
                println!("{line}");
            }
            let errors: String = String::from_utf8_lossy(&out.stderr).chars().take(400).collect();
            if !errors.trim().is_empty() {
                println!("KEY errors: {errors}");
            }
        }
        Err(error) => println!("KEY the wait failed: {error}"),
    }
}
