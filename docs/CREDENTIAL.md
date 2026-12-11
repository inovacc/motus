# The platform credential
<!-- rev:005 (RFC 3339) 2026-12-11T11:33:45Z -->

**The credential is optional.** Without it Motus is a complete MCP server: every desktop tool works, and the agent
you already use decides each step. The credential turns on one more thing, Motus's **own agent**: `motus do`, and the tools `motus_execute` and
`motus_submit`, ask a language model what to do next, and that model is served by the Inovacc AI platform at
`https://ai.inovacc.dev`. The credential is the key that lets your copy of Motus make those calls.

Model calls are billed to the account that owns the key.

## Getting a key

Keys are created in the developer portal, <https://developer.inovacc.dev>, with an Inovacc account. A key is the
text `aik_` followed by 64 hexadecimal characters. Copy it when the portal shows it.

Treat it like a password. Do not put it in a file, a script, a command line, a chat or a screenshot.

## Giving it to Motus

Either way stores it once per Windows user, per machine.

**From the tray.** Start Motus (double-click `motus.exe`, or `motus run`). Right-click its icon in the
notification area and choose **Credencial de la plataforma…**. Windows shows its own credential dialog; paste
the key in the password field and accept. Motus answers that the credential was stored.

**From a terminal.** Copy the key, then:

```powershell
Get-Clipboard | motus ai key set
```

Or run `motus ai key set` alone and type or paste the key, then press Enter. The terminal shows `aik_` and
the next four characters, and a `*` for each other one; Ctrl+C stores nothing.

Motus never takes the key as an argument. Once stored it names it only as `aik_` with four characters at each
end (`aik_1a2b…9f3c`), so you can tell which key it is.

Then check it. This makes one small model call and costs a few tokens:

```powershell
motus ai check
```

Exit code 0 means the platform answered. Otherwise the output carries a code that says why not.

## Without a key

Nothing has to be done. `motus run`, `motus mcp setup` and every desktop tool work. `motus do`, `motus_execute`
and `motus_submit` answer `ai_key_missing` and change nothing on the desktop.

## Where the key is kept

In `%LOCALAPPDATA%\Motus\ai_key.dpapi`, encrypted with Windows DPAPI for your Windows user on this machine.

- Another user, or the same file copied to another machine, cannot decrypt it. Each machine is given the key once.
- Motus does not write the key in clear to disk or to its reports.
- To remove it, delete that file. To replace it, store a new one: it overwrites the old.
- Motus cannot revoke or rotate a key. Do that in the portal; then store the new key here.

## What Motus needs from the network

Outbound HTTPS to `ai.inovacc.dev`, and nothing else. Without a stored key the agent does not start; the
desktop tools keep working.

| Setting | What it does |
|---|---|
| `[ai] base_url` in the configuration | The platform's address. Only an `https://` address is accepted. |
| Certificates | A server is trusted when the Windows certificate store trusts it or when it chains to a built-in Mozilla root. A company product that re-signs TLS with a root installed in Windows therefore works. A failed check is reported as `tls: unknown issuer` (or `expired`, `name mismatch`) and is never retried or accepted anyway. |
| `MOTUS_AI_PROXY` (environment) | `http://host:port`. Every model call goes through that proxy and nothing else: `HTTPS_PROXY`, `NO_PROXY` and the system proxy are ignored. A value that is not such an address fails every call: a proxy that was asked for is never gone around. |
| `HTTPS_PROXY`, `NO_PROXY` (environment), then the Windows system proxy | Used when `MOTUS_AI_PROXY` is not set. Loopback addresses are never proxied. A proxy that refuses the call is reported as `proxy: 407` or `proxy: ...`. |

## What is sent

To choose its next step the agent sends the model your objective and what it read from the windows it works
on: titles, the names and kinds of controls, text on screen, and screen captures when it takes them. Do not give
Motus an objective over windows that show something you would not send to the platform.

What you type into a field through Motus is recorded in its reports by length, not by content.
