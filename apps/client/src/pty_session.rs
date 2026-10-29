use portable_pty::{native_pty_system, ChildKiller, CommandBuilder, MasterPty, PtySize};
use std::collections::HashMap;
use std::io::{Read, Write};
#[cfg(target_os = "windows")]
use std::path::Path;
use std::sync::{mpsc, Arc, Mutex};
use tokio::sync::mpsc::Sender;

const MAX_CONCURRENT_SESSIONS: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq)]
struct LaunchCommand {
    program: String,
    args: Vec<String>,
}

/// Remove embedded NULs and surrounding whitespace from process launch values.
/// Returns `None` when the cleaned value is empty.
fn sanitize_spawn_value(raw: &str) -> Option<String> {
    let cleaned = raw.replace('\0', "");
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn resolve_launch_command(name: &str) -> Result<LaunchCommand, String> {
    let cleaned = sanitize_spawn_value(name)
        .ok_or_else(|| "claude binary path is empty after sanitization".to_string())?;

    #[cfg(target_os = "windows")]
    {
        Ok(resolve_windows_launch_command(&cleaned))
    }

    #[cfg(not(target_os = "windows"))]
    {
        Ok(LaunchCommand {
            program: cleaned,
            args: Vec::new(),
        })
    }
}

#[cfg(target_os = "windows")]
fn resolve_windows_launch_command(name: &str) -> LaunchCommand {
    let binary = resolve_binary(name);
    if is_cmd_script(&binary) || Path::new(&binary).extension().is_none() {
        LaunchCommand {
            program: "cmd.exe".to_string(),
            args: vec!["/D".to_string(), "/C".to_string(), binary],
        }
    } else {
        LaunchCommand {
            program: binary,
            args: Vec::new(),
        }
    }
}

#[cfg(target_os = "windows")]
fn is_cmd_script(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat"))
        .unwrap_or(false)
}

/// Resolve a binary for Windows spawn:
/// 1) direct path with extension
/// 2) add executable/script extension next to provided path
/// 3) if a bare command name, search PATH and prefer .exe/.cmd/.bat
/// 4) fallback to original value
#[cfg(target_os = "windows")]
fn resolve_binary(name: &str) -> String {
    let p = Path::new(name);
    if p.extension().is_some() {
        return name.to_string();
    }

    for ext in &["exe", "cmd", "bat"] {
        let candidate = p.with_extension(ext);
        if candidate.is_file() {
            return candidate.to_string_lossy().to_string();
        }
    }

    let looks_like_path = name.contains('\\') || name.contains('/') || name.contains(':');
    if !looks_like_path {
        if let Some(candidate) = resolve_from_path(name) {
            return candidate;
        }
    }

    name.to_string()
}

#[cfg(target_os = "windows")]
fn resolve_from_path(name: &str) -> Option<String> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let base = dir.join(name);
        if base.is_file() {
            return Some(base.to_string_lossy().to_string());
        }
        for ext in &["exe", "cmd", "bat"] {
            let candidate = base.with_extension(ext);
            if candidate.is_file() {
                return Some(candidate.to_string_lossy().to_string());
            }
        }
    }
    None
}

#[cfg(not(target_os = "windows"))]
fn resolve_binary(name: &str) -> String {
    name.to_string()
}

#[derive(Debug, Clone)]
pub struct PtyOutput {
    pub session_id: String,
    pub chunk: String,
    pub data: Vec<u8>,
    pub done: bool,
}

enum Control {
    Input(String),
    Resize(PtySize),
    Stop,
}
struct PtyHandle {
    control: mpsc::SyncSender<Control>,
    killer: Box<dyn ChildKiller + Send>,
}
#[derive(Clone)]
pub struct PtySessionManager {
    sessions: Arc<Mutex<HashMap<String, PtyHandle>>>,
    known: Arc<Mutex<std::collections::HashSet<String>>>,
    workers: Arc<Mutex<Vec<std::thread::JoinHandle<()>>>>,
}
impl PtySessionManager {
    pub fn new() -> Self {
        Self {
            sessions: Default::default(),
            known: Default::default(),
            workers: Default::default(),
        }
    }
    pub fn has_session(&self, id: &str) -> bool {
        self.sessions.lock().unwrap().contains_key(id)
    }
    pub fn session_ids(&self) -> Vec<String> {
        self.known.lock().unwrap().iter().cloned().collect()
    }
    pub fn acknowledge_exit(&self, id: &str) {
        self.known.lock().unwrap().remove(id);
    }
    pub fn spawn(
        &self,
        id: &str,
        program: &str,
        extra_args: Vec<String>,
        output: Sender<PtyOutput>,
        cwd: Option<&str>,
    ) -> Result<(), String> {
        let mut sessions = self.sessions.lock().unwrap();
        if sessions.contains_key(id) {
            return Ok(());
        }
        if sessions.len() >= MAX_CONCURRENT_SESSIONS {
            return Err("too many PTY sessions".into());
        }
        let launch = resolve_launch_command(program)?;
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| e.to_string())?;
        let mut command = CommandBuilder::new(&launch.program);
        for arg in launch.args.into_iter().chain(extra_args) {
            command.arg(arg);
        }
        if let Some(cwd) = cwd.and_then(sanitize_spawn_value) {
            command.cwd(cwd);
        }
        let mut child = pair
            .slave
            .spawn_command(command)
            .map_err(|e| e.to_string())?;
        drop(pair.slave);
        let setup = (|| {
            let reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
            let writer = pair.master.take_writer().map_err(|e| e.to_string())?;
            Ok::<_, String>((reader, writer))
        })();
        let (mut reader, mut writer) = match setup {
            Ok(pair) => pair,
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e);
            }
        };
        let master: Arc<Mutex<Option<Box<dyn MasterPty + Send>>>> =
            Arc::new(Mutex::new(Some(pair.master)));
        let (control_tx, control_rx) = mpsc::sync_channel(256);
        sessions.insert(
            id.into(),
            PtyHandle {
                control: control_tx.clone(),
                killer: child.clone_killer(),
            },
        );
        self.known.lock().unwrap().insert(id.into());
        drop(sessions);
        let master_write = master.clone();
        let writer_thread = std::thread::spawn(move || {
            while let Ok(control) = control_rx.recv() {
                match control {
                    Control::Input(data) => {
                        if writer
                            .write_all(data.as_bytes())
                            .and_then(|_| writer.flush())
                            .is_err()
                        {
                            break;
                        }
                    }
                    Control::Resize(size) => {
                        if let Some(pty) = master_write.lock().unwrap().as_ref() {
                            let _ = pty.resize(size);
                        }
                    }
                    Control::Stop => break,
                }
            }
        });
        let watcher_thread = std::thread::spawn(move || {
            let _ = child.wait();
            // Closing ConPTY after child exit releases readers on Windows. Only
            // the reader publishes done, after all bytes preceding EOF.
            master.lock().unwrap().take();
            let _ = control_tx.send(Control::Stop);
        });
        let id = id.to_owned();
        let manager = self.clone();
        let reader_thread = std::thread::spawn(move || {
            let mut decoder = crate::decoder::Utf8Decoder::default();
            let mut buffer = [0u8; 4096];
            loop {
                match reader.read(&mut buffer) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let event = PtyOutput {
                            session_id: id.clone(),
                            chunk: decoder.push(&buffer[..n], false),
                            data: buffer[..n].to_vec(),
                            done: false,
                        };
                        if output.blocking_send(event).is_err() {
                            manager.kill(&id);
                            return;
                        }
                    }
                }
            }
            manager.kill(&id);
            let _ = output.blocking_send(PtyOutput {
                session_id: id,
                chunk: decoder.push(&[], true),
                data: Vec::new(),
                done: true,
            });
        });
        let mut workers = self.workers.lock().unwrap();
        let mut pending = Vec::new();
        for handle in workers.drain(..) {
            if handle.is_finished() {
                let _ = handle.join();
            } else {
                pending.push(handle);
            }
        }
        pending.extend([writer_thread, watcher_thread, reader_thread]);
        *workers = pending;
        Ok(())
    }
    pub fn write_input(&self, id: &str, data: &str) -> Result<(), String> {
        if data.is_empty() {
            return Ok(());
        }
        let tx = self
            .sessions
            .lock()
            .unwrap()
            .get(id)
            .map(|h| h.control.clone())
            .ok_or("session not running")?;
        tx.try_send(Control::Input(data.into()))
            .map_err(|_| "terminal input queue full or closed".into())
    }
    pub fn resize(&self, id: &str, cols: u16, rows: u16) {
        if let Some(handle) = self.sessions.lock().unwrap().get(id) {
            let _ = handle.control.try_send(Control::Resize(PtySize {
                cols: cols.max(1),
                rows: rows.max(1),
                pixel_width: 0,
                pixel_height: 0,
            }));
        }
    }
    pub fn kill(&self, id: &str) {
        if let Some(mut handle) = self.sessions.lock().unwrap().remove(id) {
            let _ = handle.killer.kill();
        }
    }
    pub fn kill_all(&self) {
        let ids: Vec<_> = self.sessions.lock().unwrap().keys().cloned().collect();
        for id in ids {
            self.kill(&id);
        }
    }
    pub fn join(&self) {
        let handles: Vec<_> = self.workers.lock().unwrap().drain(..).collect();
        for handle in handles {
            let _ = handle.join();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sanitize_spawn_value() {
        assert_eq!(
            sanitize_spawn_value("  claude  "),
            Some("claude".to_string())
        );
        assert_eq!(
            sanitize_spawn_value(" \0C:\\tools\\claude\0 "),
            Some("C:\\tools\\claude".to_string())
        );
        assert_eq!(sanitize_spawn_value(" \0 \t "), None);
    }

    #[test]
    fn test_resolve_launch_command_rejects_empty() {
        assert!(resolve_launch_command("").is_err());
        assert!(resolve_launch_command(" \0 ").is_err());
    }

    #[test]
    fn test_resolve_binary_keeps_extension() {
        assert_eq!(resolve_binary("claude.exe"), "claude.exe");
        assert_eq!(resolve_binary("claude.cmd"), "claude.cmd");
        assert_eq!(resolve_binary("/usr/bin/claude"), "/usr/bin/claude");
    }

    #[test]
    fn test_resolve_binary_fallback_when_not_found() {
        // A name with no matching file on disk returns as-is.
        // The binary will fail to launch later, but that's a user configuration issue.
        let resolved = resolve_binary("nonexistent-binary-name");
        assert_eq!(resolved, "nonexistent-binary-name");
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn test_windows_cmd_script_is_wrapped_with_cmd_exe() {
        let launch = resolve_windows_launch_command("claude.cmd");
        assert!(launch.program.eq_ignore_ascii_case("cmd.exe"));
        assert_eq!(launch.args, vec!["/D", "/C", "claude.cmd"]);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn test_windows_extensionless_is_wrapped_with_cmd_exe() {
        let launch = resolve_windows_launch_command("claude");
        assert!(launch.program.eq_ignore_ascii_case("cmd.exe"));
        assert_eq!(launch.args[0], "/D");
        assert_eq!(launch.args[1], "/C");
    }
}

#[cfg(test)]
mod lifecycle_tests {
    use super::*;
    #[tokio::test]
    async fn real_pty_delivers_output_before_exactly_one_eof() {
        let manager = PtySessionManager::new();
        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        #[cfg(windows)]
        let (program, args) = (
            "cmd.exe",
            vec!["/D".into(), "/C".into(), "echo PTY_LIFECYCLE_MARKER".into()],
        );
        #[cfg(not(windows))]
        let (program, args) = (
            "/bin/sh",
            vec!["-c".into(), "printf PTY_LIFECYCLE_MARKER".into()],
        );
        let start = manager.clone();
        tokio::task::spawn_blocking(move || start.spawn("fixture", program, args, tx, None))
            .await
            .unwrap()
            .unwrap();
        let mut text = String::new();
        let mut done = 0;
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while let Some(output) = rx.recv().await {
                text.push_str(&output.chunk);
                #[cfg(windows)]
                if text.contains("\x1b[6n") {
                    let _ = manager.write_input("fixture", "\x1b[1;1R");
                }
                if output.done {
                    done += 1;
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("PTY workers did not finish; output={text:?}"));
        assert!(text.contains("PTY_LIFECYCLE_MARKER"), "{text:?}");
        assert_eq!(done, 1);
        assert!(!manager.has_session("fixture"));
        assert!(manager.session_ids().contains(&"fixture".to_owned()));
        manager.acknowledge_exit("fixture");
        tokio::task::spawn_blocking(move || manager.join())
            .await
            .unwrap();
    }
}
