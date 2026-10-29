use std::path::Path;

use futures_util::{SinkExt, StreamExt};
use tokio::sync::mpsc;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;
use tracing::{info, warn};

use crate::config::Config;
use crate::protocol::{ClientMessage, DirectoryEntry, ServerMessage};
use crate::pty_session::PtySessionManager;

/// PTYs and bounded unacknowledged output belong to the process, not a socket.
pub struct ClientRuntime {
    pub manager: PtySessionManager,
    pub output_tx: mpsc::Sender<crate::pty_session::PtyOutput>,
    pub output_rx: mpsc::Receiver<crate::pty_session::PtyOutput>,
    pending: std::collections::VecDeque<PendingOutput>,
    sequences: std::collections::HashMap<String, u64>,
}
struct PendingOutput {
    id: String,
    sequence: u64,
    done: bool,
    wire: String,
}
impl ClientRuntime {
    pub fn new() -> Self {
        let (output_tx, output_rx) = mpsc::channel(256);
        Self {
            manager: PtySessionManager::new(),
            output_tx,
            output_rx,
            pending: Default::default(),
            sequences: Default::default(),
        }
    }
    fn remember(&mut self, output: crate::pty_session::PtyOutput) -> String {
        use base64::Engine;
        let sequence = self.sequences.entry(output.session_id.clone()).or_default();
        *sequence += 1;
        let payload = crate::protocol::ResultChunkPayload {
            session_id: output.session_id.clone(),
            chunk: output.chunk,
            done: output.done,
            sequence: Some(*sequence),
            replay: None,
            data_base64: Some(base64::engine::general_purpose::STANDARD.encode(&output.data)),
        };
        let wire =
            serde_json::to_string(&crate::protocol::DeviceEvent::ResultChunk(payload)).unwrap();
        self.pending.push_back(PendingOutput {
            id: output.session_id,
            sequence: *sequence,
            done: output.done,
            wire: wire.clone(),
        });
        wire
    }
    fn acknowledge(&mut self, id: &str, sequence: u64) {
        let exited = self
            .pending
            .iter()
            .any(|event| event.id == id && event.sequence <= sequence && event.done);
        self.pending
            .retain(|event| event.id != id || event.sequence > sequence);
        if exited {
            self.manager.acknowledge_exit(id);
            self.sequences.remove(id);
        }
    }
}

async fn send_message(
    socket: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
    message: Message,
) -> Result<(), String> {
    tokio::time::timeout(std::time::Duration::from_secs(10), socket.send(message))
        .await
        .map_err(|_| "send timed out".to_owned())?
        .map_err(|e| e.to_string())
}

pub async fn connect_and_run(config: &Config, runtime: &mut ClientRuntime) -> Result<(), String> {
    let (mut socket, _) = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        connect_async(&config.server_url),
    )
    .await
    .map_err(|_| "connection timed out")?
    .map_err(|e| e.to_string())?;
    send_message(
        &mut socket,
        Message::Text(
            ClientMessage::register(
                &config.client_token,
                &config.device_name,
                &config.client_version,
                &config.device_id,
            )
            .into(),
        ),
    )
    .await
    .map_err(|e| e.to_string())?;
    let registered = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            match socket.next().await {
                Some(Ok(Message::Text(text))) => match serde_json::from_str::<ServerMessage>(&text)
                {
                    Ok(ServerMessage::Registered { payload }) => return Ok(payload),
                    Ok(ServerMessage::Error { payload }) => {
                        return Err(format!("registration rejected: {}", payload.message))
                    }
                    _ => continue,
                },
                Some(Ok(Message::Ping(_))) => {
                    let _ = socket.flush().await;
                }
                _ => return Err("connection closed during registration".into()),
            }
        }
    })
    .await
    .map_err(|_| "registration timed out")??;
    let acknowledges = registered.protocol_version.unwrap_or(1) >= 2;
    info!(device_id=%registered.device_id,"registered with server");
    for event in &runtime.pending {
        send_message(&mut socket, Message::Text(event.wire.clone().into()))
            .await
            .map_err(|e| e.to_string())?;
    }
    if !acknowledges {
        for id in runtime
            .pending
            .iter()
            .filter(|event| event.done)
            .map(|event| event.id.clone())
            .collect::<Vec<_>>()
        {
            runtime.manager.acknowledge_exit(&id);
            runtime.sequences.remove(&id);
        }
        runtime.pending.clear();
    }
    let snapshot_ids = runtime.manager.session_ids();
    if acknowledges {
        let snapshot =
            serde_json::json!({"type":"session_snapshot","payload":{"session_ids":snapshot_ids}});
        send_message(&mut socket, Message::Text(snapshot.to_string().into()))
            .await
            .map_err(|e| e.to_string())?;
    }
    let (outbound_tx, mut outbound_rx) = mpsc::channel::<String>(64);
    loop {
        tokio::select! {
            incoming=socket.next()=>{
                match incoming {
                    Some(Ok(Message::Text(text)))=>{
                        match serde_json::from_str::<ServerMessage>(&text) {
                            Ok(ServerMessage::ResultAck{payload})=>runtime.acknowledge(&payload.session_id,payload.sequence),
                            Ok(ServerMessage::SyncSessions{payload})=>{
                                for id in &snapshot_ids {if !payload.session_ids.contains(id){runtime.manager.kill(id);runtime.manager.acknowledge_exit(id);runtime.pending.retain(|e|e.id!=*id);}}
                            }
                            _=>if let Err(error)=handle_server_message(&text,&outbound_tx,&runtime.output_tx,&runtime.manager).await {
                                if error=="kicked" { return Err(error); }
                                return Err(error);
                            },
                        }
                    }
                    Some(Ok(Message::Ping(_)))=>{socket.flush().await.map_err(|e|e.to_string())?;}
                    Some(Ok(Message::Close(_)))|None=>break,
                    Some(Err(error))=>return Err(error.to_string()),
                    _=>{},
                }
            }
            Some(message)=outbound_rx.recv(),if runtime.pending.len()<256=>{
                let output=serde_json::from_str::<crate::protocol::DeviceEvent>(&message).ok().and_then(|event| match event {crate::protocol::DeviceEvent::ResultChunk(payload)=>Some(payload),_=>None});
                let (message,failure)=if let Some(payload)=output {
                    let id=payload.session_id.clone();
                    let wire=runtime.remember(crate::pty_session::PtyOutput{session_id:payload.session_id,data:payload.chunk.as_bytes().to_vec(),chunk:payload.chunk,done:payload.done});
                    (wire,Some(id))
                }else{(message,None)};
                tokio::time::timeout(std::time::Duration::from_secs(10),socket.send(Message::Text(message.into()))).await.map_err(|_|"send timed out")?.map_err(|e|e.to_string())?;
                if !acknowledges {if let Some(id)=failure {let seq=*runtime.sequences.get(&id).unwrap();runtime.acknowledge(&id,seq);}}
            }
            Some(output)=runtime.output_rx.recv(),if runtime.pending.len()<256=>{
                let id=output.session_id.clone();let wire=runtime.remember(output);
                tokio::time::timeout(std::time::Duration::from_secs(10),socket.send(Message::Text(wire.into()))).await.map_err(|_|"send timed out")?.map_err(|e|e.to_string())?;
                if !acknowledges {let seq=*runtime.sequences.get(&id).unwrap();runtime.acknowledge(&id,seq);}
            }
        }
    }
    Ok(())
}

const DEFAULT_PROGRAM: &str = "claude";

fn extra_args_for(program: &str) -> Vec<String> {
    match program {
        "claude" => vec!["--permission-mode".into(), "auto".into()],
        _ => Vec::new(),
    }
}

/// List contents of a directory. Returns entries sorted: directories first, then files.
/// When path is empty or None, returns platform-appropriate roots:
/// - Unix: ["/"]
/// - Windows: drive letters like "C:\", "D:\", etc.
fn list_directory_contents(path: Option<&str>) -> Vec<DirectoryEntry> {
    let path_str = match path {
        Some(p) if !p.is_empty() => p,
        _ => return list_roots(),
    };

    let dir_path = Path::new(path_str);
    if !dir_path.exists() || !dir_path.is_dir() {
        return Vec::new();
    }

    let mut entries = Vec::new();

    // Add parent directory entry if not at root
    if let Some(parent) = dir_path.parent() {
        if parent != dir_path {
            entries.push(DirectoryEntry {
                name: "..".into(),
                is_dir: true,
                size: None,
            });
        }
    }

    // Read directory contents
    if let Ok(read_dir) = std::fs::read_dir(dir_path) {
        for entry in read_dir.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
            let size = if !is_dir {
                entry.metadata().ok().map(|m| m.len())
            } else {
                None
            };
            entries.push(DirectoryEntry { name, is_dir, size });
        }
    }

    // Sort: directories first, then files, alphabetically
    entries.sort_by(|a, b| {
        if a.is_dir != b.is_dir {
            b.is_dir.cmp(&a.is_dir)
        } else {
            a.name.to_lowercase().cmp(&b.name.to_lowercase())
        }
    });

    entries
}

fn list_roots() -> Vec<DirectoryEntry> {
    #[cfg(windows)]
    {
        let mut entries = Vec::new();
        // List all available drive letters
        for letter in 'A'..='Z' {
            let drive = format!("{}:\\", letter);
            let path = Path::new(&drive);
            if path.exists() {
                entries.push(DirectoryEntry {
                    name: drive,
                    is_dir: true,
                    size: None,
                });
            }
        }
        entries
    }
    #[cfg(not(windows))]
    {
        vec![DirectoryEntry {
            name: "/".into(),
            is_dir: true,
            size: None,
        }]
    }
}

async fn handle_server_message(
    text: &str,
    outbound_tx: &mpsc::Sender<String>,
    result_tx: &mpsc::Sender<crate::pty_session::PtyOutput>,
    pty_mgr: &PtySessionManager,
) -> Result<(), String> {
    // Handle "__kick__" text message
    if text == "__kick__" {
        info!("received kick signal — connection replaced");
        return Err("kicked".into());
    }

    let msg = serde_json::from_str::<ServerMessage>(text).map_err(|e| e.to_string())?;
    {
        match msg {
            ServerMessage::TerminalInput { payload } => {
                let sid = payload.session_id;
                if !pty_mgr.has_session(&sid) {
                    let cwd = payload.cwd.clone();
                    let program = payload
                        .program
                        .as_deref()
                        .filter(|p| !p.is_empty())
                        .unwrap_or(DEFAULT_PROGRAM);
                    let manager = pty_mgr.clone();
                    let id = sid.clone();
                    let program = program.to_owned();
                    let tx = result_tx.clone();
                    let result = tokio::task::spawn_blocking(move || {
                        manager.spawn(&id, &program, extra_args_for(&program), tx, cwd.as_deref())
                    })
                    .await
                    .map_err(|e| e.to_string())?;
                    if let Err(error) = result {
                        let failure = serde_json::json!({"type":"result_chunk","payload":{"session_id":sid,"chunk":format!("\r\nPTY start failed: {error}\r\n"),"done":true}});
                        outbound_tx
                            .try_send(failure.to_string())
                            .map_err(|_| "control queue full")?;
                        return Ok(());
                    }
                    let _ = outbound_tx.try_send(ClientMessage::status_update(true, true));
                }
                pty_mgr.write_input(&sid, &payload.data)?;
            }
            ServerMessage::TerminalResize { payload } => {
                pty_mgr.resize(&payload.session_id, payload.cols, payload.rows);
            }
            ServerMessage::SessionClosed { payload } => {
                pty_mgr.kill(&payload.session_id);
                let _ = outbound_tx.try_send(ClientMessage::status_update(true, false));
            }
            ServerMessage::Command { payload } => {
                // Backward compat: treat as terminal_input with command text + Enter
                let _ = outbound_tx.try_send(ClientMessage::status_update(true, true));
                let sid = payload.session_id;
                if !pty_mgr.has_session(&sid) {
                    let manager = pty_mgr.clone();
                    let id = sid.clone();
                    let tx = result_tx.clone();
                    tokio::task::spawn_blocking(move || {
                        manager.spawn(
                            &id,
                            DEFAULT_PROGRAM,
                            extra_args_for(DEFAULT_PROGRAM),
                            tx,
                            None,
                        )
                    })
                    .await
                    .map_err(|e| e.to_string())??;
                }
                let input = payload.command + "\r";
                pty_mgr.write_input(&sid, &input)?;
            }
            ServerMessage::Ping => {
                let _ = outbound_tx.try_send(ClientMessage::pong());
            }
            ServerMessage::ListDirectory { payload } => {
                let entries = list_directory_contents(payload.path.as_deref());
                let resp = ClientMessage::directory_list(
                    &payload.request_id,
                    payload.path.as_deref().unwrap_or(""),
                    &entries,
                );
                let _ = outbound_tx.try_send(resp);
            }
            _ => {
                warn!(msg = %text, "unexpected server message");
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_pty_mgr() -> PtySessionManager {
        PtySessionManager::new()
    }

    #[tokio::test]
    async fn test_kick_message() {
        let (out_tx, _out_rx) = mpsc::channel(256);
        let (res_tx, _res_rx) = mpsc::channel(256);
        let pty_mgr = test_pty_mgr();

        let result = handle_server_message("__kick__", &out_tx, &res_tx, &pty_mgr).await;
        assert!(result.is_err());
        assert_eq!(result.unwrap_err(), "kicked");
    }

    #[tokio::test]
    async fn test_ping_message() {
        let (out_tx, mut out_rx) = mpsc::channel(256);
        let (res_tx, _res_rx) = mpsc::channel(256);
        let pty_mgr = test_pty_mgr();

        let result = handle_server_message(
            r#"{"type":"ping","payload":{}}"#,
            &out_tx,
            &res_tx,
            &pty_mgr,
        )
        .await;
        assert!(result.is_ok());

        let sent = out_rx.try_recv().unwrap();
        assert!(sent.contains("pong"));
    }

    #[tokio::test]
    async fn test_terminal_input_message() {
        let (out_tx, _out_rx) = mpsc::channel(256);
        let (res_tx, _res_rx) = mpsc::channel(256);
        let pty_mgr = test_pty_mgr();

        let result = handle_server_message(
            r#"{"type":"terminal_input","payload":{"session_id":"s1","data":"h","cwd":"/tmp","program":"/remote-claude-test/missing.exe"}}"#,
            &out_tx,
            &res_tx,
            &pty_mgr,
        )
        .await;
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn test_terminal_input_with_program_field() {
        let (out_tx, _out_rx) = mpsc::channel(256);
        let (res_tx, _res_rx) = mpsc::channel(256);
        let pty_mgr = test_pty_mgr();

        let result = handle_server_message(
            r#"{"type":"terminal_input","payload":{"session_id":"s2","data":"h","cwd":null,"program":"/remote-claude-test/missing.exe"}}"#,
            &out_tx, &res_tx, &pty_mgr,
        )
        .await;
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn test_session_closed_message() {
        let (out_tx, _out_rx) = mpsc::channel(256);
        let (res_tx, _res_rx) = mpsc::channel(256);
        let pty_mgr = test_pty_mgr();

        let result = handle_server_message(
            r#"{"type":"session_closed","payload":{"session_id":"s1"}}"#,
            &out_tx,
            &res_tx,
            &pty_mgr,
        )
        .await;
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn failed_spawn_uses_bounded_priority_queue() {
        let (out_tx, mut out_rx) = mpsc::channel(1);
        let (res_tx, _res_rx) = mpsc::channel(1);
        let manager = test_pty_mgr();
        let text = r#"{"type":"terminal_input","payload":{"session_id":"fixture","data":"","program":"/missing-remote-claude-fixture/no-such-program.exe"}}"#;
        handle_server_message(text, &out_tx, &res_tx, &manager)
            .await
            .unwrap();
        let failure: serde_json::Value =
            serde_json::from_str(&out_rx.recv().await.unwrap()).unwrap();
        assert_eq!(failure["type"], "result_chunk");
        assert_eq!(failure["payload"]["done"], true);
        assert!(!manager.has_session("fixture"));
    }

    #[tokio::test]
    async fn real_socket_replays_unacknowledged_output_after_reconnect() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let config = Config {
            server_url: format!("ws://{}", listener.local_addr().unwrap()),
            client_token: "fixture-token".into(),
            device_name: "Desk".into(),
            client_version: "test".into(),
            max_retry_delay_secs: 1,
            device_id: "d".into(),
        };
        let peer = tokio::spawn(async move {
            let mut original = None;
            for round in 0..2 {
                let (tcp, _) = listener.accept().await.unwrap();
                let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
                let registration = socket.next().await.unwrap().unwrap().into_text().unwrap();
                assert_eq!(
                    serde_json::from_str::<serde_json::Value>(&registration).unwrap()["type"],
                    "register"
                );
                socket
                    .send(Message::Text(
                        r#"{"type":"registered","payload":{"device_id":"d","protocol_version":2}}"#
                            .into(),
                    ))
                    .await
                    .unwrap();
                let output = socket.next().await.unwrap().unwrap().into_text().unwrap();
                if let Some(ref original) = original {
                    assert_eq!(&output, original);
                } else {
                    original = Some(output.clone());
                }
                let value: serde_json::Value = serde_json::from_str(&output).unwrap();
                assert_eq!(value["payload"]["sequence"], 1);
                assert_eq!(value["payload"]["chunk"], "中文🙂");
                if round == 1 {
                    socket
                        .send(Message::Text(
                            r#"{"type":"result_ack","payload":{"session_id":"s","sequence":1}}"#
                                .into(),
                        ))
                        .await
                        .unwrap();
                    let snapshot = socket.next().await.unwrap().unwrap().into_text().unwrap();
                    assert_eq!(
                        serde_json::from_str::<serde_json::Value>(&snapshot).unwrap()["type"],
                        "session_snapshot"
                    );
                }
                socket.close(None).await.unwrap();
            }
        });
        let mut runtime = ClientRuntime::new();
        runtime.remember(crate::pty_session::PtyOutput {
            session_id: "s".into(),
            chunk: "中文🙂".into(),
            data: "中文🙂".as_bytes().to_vec(),
            done: false,
        });
        let _ = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            connect_and_run(&config, &mut runtime),
        )
        .await
        .unwrap();
        assert_eq!(runtime.pending.len(), 1);
        let _ = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            connect_and_run(&config, &mut runtime),
        )
        .await
        .unwrap();
        peer.await.unwrap();
        assert!(runtime.pending.is_empty());
    }

    #[test]
    fn output_replays_until_ack_and_duplicate_ack_is_harmless() {
        let mut runtime = ClientRuntime::new();
        for done in [false, true] {
            runtime.remember(crate::pty_session::PtyOutput {
                session_id: "s".into(),
                chunk: "中文🙂".into(),
                data: "中文🙂".as_bytes().to_vec(),
                done,
            });
        }
        assert_eq!(runtime.pending.len(), 2);
        assert_eq!(runtime.pending[0].sequence, 1);
        assert_eq!(runtime.pending[1].sequence, 2);
        let replay = runtime.pending[0].wire.clone();
        assert!(replay.contains("data_base64"));
        runtime.acknowledge("other", 100);
        assert_eq!(runtime.pending.len(), 2);
        runtime.acknowledge("s", 1);
        assert_eq!(runtime.pending.len(), 1);
        runtime.acknowledge("s", 1);
        assert_eq!(runtime.pending.len(), 1);
        runtime.acknowledge("s", 2);
        assert!(runtime.pending.is_empty());
        assert!(!runtime.sequences.contains_key("s"));
    }

    #[tokio::test]
    async fn test_unknown_message() {
        let (out_tx, _out_rx) = mpsc::channel(256);
        let (res_tx, _res_rx) = mpsc::channel(256);
        let pty_mgr = test_pty_mgr();

        let result = handle_server_message(
            r#"{"type":"unknown","payload":{}}"#,
            &out_tx,
            &res_tx,
            &pty_mgr,
        )
        .await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn test_invalid_json() {
        let (out_tx, _out_rx) = mpsc::channel(256);
        let (res_tx, _res_rx) = mpsc::channel(256);
        let pty_mgr = test_pty_mgr();

        let result = handle_server_message("not json", &out_tx, &res_tx, &pty_mgr).await;
        assert!(result.is_err());
    }
}
