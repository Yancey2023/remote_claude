use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;
pub const PROTOCOL_VERSION: u16 = 2;

/// Messages received from the server.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(tag = "type")]
pub enum ServerMessage {
    #[serde(rename = "ping")]
    Ping,
    #[serde(rename = "registered")]
    Registered { payload: RegisteredPayload },
    #[serde(rename = "command")]
    Command { payload: CommandPayload },
    #[serde(rename = "terminal_input")]
    TerminalInput { payload: TerminalInputPayload },
    #[serde(rename = "terminal_resize")]
    TerminalResize { payload: TerminalResizePayload },
    #[serde(rename = "session_closed")]
    SessionClosed { payload: SessionClosedPayload },
    #[serde(rename = "list_directory")]
    ListDirectory { payload: ListDirectoryPayload },
    #[serde(rename = "result_ack")]
    ResultAck { payload: ResultAckPayload },
    #[serde(rename = "sync_sessions")]
    SyncSessions { payload: SessionSnapshotPayload },
    #[serde(rename = "error")]
    Error { payload: ErrorPayload },
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct RegisteredPayload {
    pub device_id: String,
    #[serde(default)]
    #[ts(optional)]
    pub protocol_version: Option<u16>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct CommandPayload {
    pub session_id: String,
    pub command: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct TerminalInputPayload {
    pub session_id: String,
    pub data: String,
    pub cwd: Option<String>,
    pub program: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct TerminalResizePayload {
    pub session_id: String,
    pub cols: u16,
    pub rows: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SessionClosedPayload {
    pub session_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ListDirectoryPayload {
    pub request_id: String,
    pub path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct DirectoryEntry {
    pub name: String,
    #[serde(rename = "is_dir")]
    pub is_dir: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub size: Option<u64>,
}

/// Messages sent to the server.
#[derive(Debug, Serialize)]
pub struct ClientMessage {
    #[serde(rename = "type")]
    pub msg_type: String,
    pub payload: Value,
}

impl ClientMessage {
    pub fn register(token: &str, name: &str, version: &str, device_id: &str) -> String {
        serde_json::json!({
            "type": "register",
            "payload": {
                "token": token,
                "name": name,
                "version": version,
                "device_id": device_id,
                "protocol_version": PROTOCOL_VERSION
            }
        })
        .to_string()
    }

    pub fn pong() -> String {
        static PONG: &str = r#"{"type":"pong","payload":{}}"#;
        PONG.to_string()
    }

    pub fn result_chunk(session_id: &str, chunk: &str, done: bool) -> String {
        #[derive(serde::Serialize)]
        struct Payload<'a> {
            session_id: &'a str,
            chunk: &'a str,
            done: bool,
        }
        #[derive(serde::Serialize)]
        struct Msg<'a> {
            #[serde(rename = "type")]
            msg_type: &'a str,
            payload: Payload<'a>,
        }
        serde_json::to_string(&Msg {
            msg_type: "result_chunk",
            payload: Payload {
                session_id,
                chunk,
                done,
            },
        })
        .expect("result_chunk serialization")
    }

    pub fn status_update(online: bool, busy: bool) -> String {
        #[derive(serde::Serialize)]
        struct Payload {
            online: bool,
            busy: bool,
        }
        #[derive(serde::Serialize)]
        struct Msg {
            #[serde(rename = "type")]
            msg_type: &'static str,
            payload: Payload,
        }
        serde_json::to_string(&Msg {
            msg_type: "status_update",
            payload: Payload { online, busy },
        })
        .expect("status_update serialization")
    }

    pub fn directory_list(request_id: &str, path: &str, entries: &[DirectoryEntry]) -> String {
        serde_json::json!({
            "type": "directory_list",
            "payload": {
                "request_id": request_id,
                "path": path,
                "entries": entries
            }
        })
        .to_string()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct RegisterPayload {
    #[serde(default)]
    #[ts(optional)]
    pub device_id: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub protocol_version: Option<u16>,
    pub token: String,
    pub name: String,
    pub version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ResultChunkPayload {
    #[serde(default)]
    #[ts(optional)]
    #[ts(type = "number")]
    pub sequence: Option<u64>,
    #[serde(default)]
    #[ts(optional)]
    pub replay: Option<bool>,
    #[serde(default)]
    #[ts(optional)]
    pub data_base64: Option<String>,
    pub session_id: String,
    pub chunk: String,
    pub done: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct StatusUpdatePayload {
    pub online: bool,
    pub busy: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct LoginResponse {
    pub token: String,
    pub user_id: String,
    pub username: String,
    pub role: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct DeviceResponse {
    pub id: String,
    pub name: String,
    pub version: String,
    pub online: bool,
    pub busy: bool,
    #[ts(type = "number")]
    pub last_seen: i64,
    pub user_id: String,
    pub username: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SessionResponse {
    pub session_id: String,
    pub ws_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SessionInfo {
    pub id: String,
    pub device_id: String,
    #[serde(default)]
    pub device_name: Option<String>,
    pub user_id: String,
    #[ts(type = "number")]
    pub created_at: i64,
    #[serde(default)]
    pub cwd: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct CreateUserRequest {
    pub username: String,
    pub password: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct UserResponse {
    pub id: String,
    pub username: String,
    pub role: String,
    pub enabled: bool,
    #[ts(type = "number")]
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ApiError {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SessionCreatedPayload {
    #[serde(default)]
    #[ts(optional)]
    pub request_id: Option<String>,
    pub session_id: String,
    pub device_id: String,
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub cwd: Option<String>,
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub program: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct DeviceStatusPayload {
    pub device_id: String,
    pub online: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct TokenResponse {
    pub token: String,
    #[ts(type = "number")]
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ErrorPayload {
    #[serde(default)]
    #[ts(optional)]
    pub request_id: Option<String>,
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub session_id: Option<String>,
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct AdminDeviceResponse {
    pub id: String,
    pub name: String,
    pub version: String,
    pub online: bool,
    pub busy: bool,
    #[ts(type = "number")]
    pub last_seen: i64,
    pub user_id: String,
    pub username: String,
    #[ts(type = "number")]
    pub registered_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct AdminSessionResponse {
    pub id: String,
    pub device_id: String,
    #[serde(default)]
    pub device_name: Option<String>,
    pub user_id: String,
    pub username: String,
    #[ts(type = "number")]
    pub created_at: i64,
    pub closed: bool,
    pub active: bool,
    #[serde(default)]
    pub cwd: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SessionDetailResponse {
    pub id: String,
    pub device_id: String,
    #[serde(default)]
    pub device_name: Option<String>,
    pub user_id: String,
    pub username: String,
    #[ts(type = "number")]
    pub created_at: i64,
    pub closed: bool,
    pub active: bool,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub history: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct DownloadFileInfo {
    pub filename: String,
    #[ts(type = "number")]
    pub size: u64,
    pub modified: String,
    #[serde(default)]
    pub platform: Option<String>,
    #[serde(default)]
    pub arch: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct EmptyPayload {}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ResultAckPayload {
    pub session_id: String,
    #[ts(type = "number")]
    pub sequence: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SessionSnapshotPayload {
    pub session_ids: Vec<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct AuthPayload {
    pub token: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct AuthOkPayload {
    pub connection_id: String,
    pub protocol_version: u16,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct CreateSessionPayload {
    pub device_id: String,
    pub cwd: Option<String>,
    pub program: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub request_id: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct AttachSessionPayload {
    pub session_id: String,
    #[serde(default)]
    #[ts(optional)]
    pub state: Option<SessionPhase>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct WebDirectoryPayload {
    pub device_id: String,
    pub path: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub request_id: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(tag = "type", content = "payload", rename_all = "snake_case")]
pub enum WebRequest {
    Auth(AuthPayload),
    CreateSession(CreateSessionPayload),
    AttachSession(AttachSessionPayload),
    CloseSession(SessionClosedPayload),
    Command(CommandPayload),
    TerminalInput(TerminalInputPayload),
    TerminalResize(TerminalResizePayload),
    ListDirectory(WebDirectoryPayload),
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct DirectoryListPayload {
    pub request_id: String,
    pub path: String,
    pub entries: Vec<DirectoryEntry>,
    #[serde(default)]
    #[ts(optional)]
    pub error: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(tag = "type", content = "payload", rename_all = "snake_case")]
pub enum DeviceEvent {
    Register(RegisterPayload),
    Pong(EmptyPayload),
    ResultChunk(ResultChunkPayload),
    StatusUpdate(StatusUpdatePayload),
    DirectoryList(DirectoryListPayload),
    SessionSnapshot(SessionSnapshotPayload),
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(tag = "type", content = "payload", rename_all = "snake_case")]
pub enum WebEvent {
    AuthOk(AuthOkPayload),
    SessionCreated(SessionCreatedPayload),
    SessionAttached(AttachSessionPayload),
    ResultChunk(ResultChunkPayload),
    SessionClosed(SessionClosedPayload),
    DeviceStatus(DeviceStatusPayload),
    DirectoryList(DirectoryListPayload),
    Error(ErrorPayload),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SessionPhase {
    Starting,
    Running,
    Disconnected,
    Exited,
    Closed,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_register_message() {
        let msg = ClientMessage::register("token-123", "my-pc", "1.0.0", "dev-abc");
        let parsed: serde_json::Value = serde_json::from_str(&msg).unwrap();
        assert_eq!(parsed["type"], "register");
        assert_eq!(parsed["payload"]["token"], "token-123");
        assert_eq!(parsed["payload"]["name"], "my-pc");
        assert_eq!(parsed["payload"]["version"], "1.0.0");
        assert_eq!(parsed["payload"]["device_id"], "dev-abc");
    }

    #[test]
    fn test_pong_message() {
        let msg = ClientMessage::pong();
        let parsed: serde_json::Value = serde_json::from_str(&msg).unwrap();
        assert_eq!(parsed["type"], "pong");
    }

    #[test]
    fn test_result_chunk() {
        let msg = ClientMessage::result_chunk("session-1", "hello world", false);
        let parsed: serde_json::Value = serde_json::from_str(&msg).unwrap();
        assert_eq!(parsed["type"], "result_chunk");
        assert_eq!(parsed["payload"]["session_id"], "session-1");
        assert_eq!(parsed["payload"]["chunk"], "hello world");
        assert!(!parsed["payload"]["done"].as_bool().unwrap());
    }

    #[test]
    fn test_result_chunk_done() {
        let msg = ClientMessage::result_chunk("session-1", "", true);
        let parsed: serde_json::Value = serde_json::from_str(&msg).unwrap();
        assert!(parsed["payload"]["done"].as_bool().unwrap());
    }

    #[test]
    fn test_status_update() {
        let msg = ClientMessage::status_update(true, false);
        let parsed: serde_json::Value = serde_json::from_str(&msg).unwrap();
        assert_eq!(parsed["type"], "status_update");
        assert!(parsed["payload"]["online"].as_bool().unwrap());
        assert!(!parsed["payload"]["busy"].as_bool().unwrap());
    }

    #[test]
    fn test_deserialize_registered() {
        let json = r#"{"type":"registered","payload":{"device_id":"dev-123"}}"#;
        let msg: ServerMessage = serde_json::from_str(json).unwrap();
        match msg {
            ServerMessage::Registered { payload } => {
                assert_eq!(payload.device_id, "dev-123");
            }
            _ => panic!("expected Registered variant"),
        }
    }

    #[test]
    fn test_deserialize_command() {
        let json = r#"{"type":"command","payload":{"session_id":"s1","command":"hello"}}"#;
        let msg: ServerMessage = serde_json::from_str(json).unwrap();
        match msg {
            ServerMessage::Command { payload } => {
                assert_eq!(payload.session_id, "s1");
                assert_eq!(payload.command, "hello");
            }
            _ => panic!("expected Command variant"),
        }
    }

    #[test]
    fn test_deserialize_terminal_input_with_program() {
        let json = r#"{"type":"terminal_input","payload":{"session_id":"s1","data":"echo hi","cwd":"/tmp","program":"powershell"}}"#;
        let msg: ServerMessage = serde_json::from_str(json).unwrap();
        match msg {
            ServerMessage::TerminalInput { payload } => {
                assert_eq!(payload.session_id, "s1");
                assert_eq!(payload.data, "echo hi");
                assert_eq!(payload.cwd, Some("/tmp".to_string()));
                assert_eq!(payload.program, Some("powershell".to_string()));
            }
            _ => panic!("expected TerminalInput variant"),
        }
    }

    #[test]
    fn test_deserialize_terminal_input_no_program() {
        let json =
            r#"{"type":"terminal_input","payload":{"session_id":"s1","data":"hello","cwd":null}}"#;
        let msg: ServerMessage = serde_json::from_str(json).unwrap();
        match msg {
            ServerMessage::TerminalInput { payload } => {
                assert_eq!(payload.session_id, "s1");
                assert_eq!(payload.data, "hello");
                assert_eq!(payload.cwd, None);
                assert_eq!(payload.program, None);
            }
            _ => panic!("expected TerminalInput variant"),
        }
    }

    #[test]
    fn test_deserialize_ping() {
        let json = r#"{"type":"ping"}"#;
        let msg: ServerMessage = serde_json::from_str(json).unwrap();
        assert!(matches!(msg, ServerMessage::Ping));
    }

    #[test]
    fn test_deserialize_terminal_input() {
        let json = r#"{"type":"terminal_input","payload":{"session_id":"s1","data":"hello","cwd":"/tmp"}}"#;
        let msg: ServerMessage = serde_json::from_str(json).unwrap();
        match msg {
            ServerMessage::TerminalInput { payload } => {
                assert_eq!(payload.session_id, "s1");
                assert_eq!(payload.data, "hello");
                assert_eq!(payload.cwd, Some("/tmp".to_string()));
            }
            _ => panic!("expected TerminalInput variant"),
        }
    }

    #[test]
    fn test_deserialize_terminal_resize() {
        let json =
            r#"{"type":"terminal_resize","payload":{"session_id":"s1","cols":120,"rows":40}}"#;
        let msg: ServerMessage = serde_json::from_str(json).unwrap();
        match msg {
            ServerMessage::TerminalResize { payload } => {
                assert_eq!(payload.session_id, "s1");
                assert_eq!(payload.cols, 120);
                assert_eq!(payload.rows, 40);
            }
            _ => panic!("expected TerminalResize variant"),
        }
    }

    #[test]
    fn test_deserialize_session_closed() {
        let json = r#"{"type":"session_closed","payload":{"session_id":"s1"}}"#;
        let msg: ServerMessage = serde_json::from_str(json).unwrap();
        match msg {
            ServerMessage::SessionClosed { payload } => {
                assert_eq!(payload.session_id, "s1");
            }
            _ => panic!("expected SessionClosed variant"),
        }
    }

    #[test]
    fn test_directory_list_message() {
        let entries = vec![
            DirectoryEntry {
                name: "..".into(),
                is_dir: true,
                size: None,
            },
            DirectoryEntry {
                name: "projects".into(),
                is_dir: true,
                size: None,
            },
            DirectoryEntry {
                name: "file.txt".into(),
                is_dir: false,
                size: Some(1024),
            },
        ];
        let msg = ClientMessage::directory_list("req-1", "/home/user", &entries);
        let parsed: serde_json::Value = serde_json::from_str(&msg).unwrap();
        assert_eq!(parsed["type"], "directory_list");
        assert_eq!(parsed["payload"]["request_id"], "req-1");
        assert_eq!(parsed["payload"]["path"], "/home/user");
        assert_eq!(parsed["payload"]["entries"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn test_deserialize_list_directory() {
        let json =
            r#"{"type":"list_directory","payload":{"request_id":"req-1","path":"/home/user"}}"#;
        let msg: ServerMessage = serde_json::from_str(json).unwrap();
        match msg {
            ServerMessage::ListDirectory { payload } => {
                assert_eq!(payload.request_id, "req-1");
                assert_eq!(payload.path, Some("/home/user".into()));
            }
            _ => panic!("expected ListDirectory variant"),
        }
    }

    #[test]
    fn test_deserialize_list_directory_empty_path() {
        let json = r#"{"type":"list_directory","payload":{"request_id":"req-2","path":null}}"#;
        let msg: ServerMessage = serde_json::from_str(json).unwrap();
        match msg {
            ServerMessage::ListDirectory { payload } => {
                assert_eq!(payload.request_id, "req-2");
                assert_eq!(payload.path, None);
            }
            _ => panic!("expected ListDirectory variant"),
        }
    }
}
