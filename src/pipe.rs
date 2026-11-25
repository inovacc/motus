//! Central MCP named-pipe server and the stdio byte relay.

use std::io;
use std::sync::Arc;

use rmcp::ServiceExt;
use tokio::io::{AsyncWriteExt, copy};
use tokio::sync::watch;
use tokio::task::JoinSet;

use crate::engine::ServerState;
use crate::mcp::MotusMcp;

pub async fn serve(state: Arc<ServerState>, mut shutdown: watch::Receiver<bool>) {
    let mut listener = match win32::pipe::create_server(true) {
        Ok(listener) => listener,
        Err(error) => {
            tracing::error!(error = %error, "central MCP named pipe unavailable");
            return;
        }
    };
    let mut sessions = JoinSet::new();

    loop {
        tokio::select! {
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    break;
                }
            }
            connected = listener.connect() => {
                if let Err(error) = connected {
                    tracing::warn!(error = %error, "named pipe accept failed");
                    match win32::pipe::create_server(false) {
                        Ok(next) => listener = next,
                        Err(error) => {
                            tracing::error!(error = %error, "central MCP named pipe stopped accepting clients");
                            break;
                        }
                    }
                    continue;
                }
                let next = match win32::pipe::create_server(false) {
                    Ok(next) => next,
                    Err(error) => {
                        tracing::error!(error = %error, "could not create the next named pipe instance");
                        break;
                    }
                };
                let accepted = std::mem::replace(&mut listener, next);
                let state = Arc::clone(&state);
                sessions.spawn(async move {
                    let service = MotusMcp::new(state)
                        .serve(accepted)
                        .await
                        .map_err(|e| format!("MCP over named pipe did not start: {e}"))?;
                    service
                        .waiting()
                        .await
                        .map_err(|e| format!("MCP over named pipe ended: {e}"))
                });
            }
            Some(_) = sessions.join_next(), if !sessions.is_empty() => {}
        }
    }
    sessions.shutdown().await;
}

/// Relays the host's MCP stream to the central instance without creating another engine.
pub async fn relay_stdio() -> Result<(), String> {
    let pipe = win32::pipe::connect().map_err(|error| {
        format!("central Motus named pipe unavailable ({error}); start `motus run` first")
    })?;
    let (mut pipe_read, mut pipe_write) = tokio::io::split(pipe);
    let mut inbound = tokio::spawn(async move {
        let mut stdin = tokio::io::stdin();
        let copied = copy(&mut stdin, &mut pipe_write).await?;
        pipe_write.shutdown().await?;
        io::Result::Ok(copied)
    });
    let mut outbound = tokio::spawn(async move {
        let mut stdout = tokio::io::stdout();
        copy(&mut pipe_read, &mut stdout).await
    });

    tokio::select! {
        result = &mut outbound => {
            let result = result
                .map_err(|e| format!("named pipe to stdout relay failed: {e}"))
                .and_then(|result| result.map_err(|e| format!("named pipe to stdout relay failed: {e}")));
            inbound.abort();
            let _ = (&mut inbound).await;
            result?;
        }
        result = &mut inbound => {
            let result = result
                .map_err(|e| format!("stdin to named pipe relay failed: {e}"))
                .and_then(|result| result.map_err(|e| format!("stdin to named pipe relay failed: {e}")));
            outbound.abort();
            let _ = (&mut outbound).await;
            result?;
        }
    }
    Ok(())
}
