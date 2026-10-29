import { useCallback, useEffect, useRef } from 'react';
import { useParams, useNavigate, useSearchParams } from 'react-router-dom';
import { useTerminalStore } from '../stores/terminalStore';
import { useAuthStore } from '../stores/authStore';
import { useDeviceStore } from '../stores/deviceStore';
import { Terminal, type TerminalHandle } from '../components/Terminal';
import { JoystickScroll } from '../components/JoystickScroll';
import { useI18n } from '../i18n';
import { useIsMobile } from '../hooks/useIsMobile';

export function TerminalPage() {
  const { t } = useI18n();
  const { id: deviceId, sessionId } = useParams<{ id: string; sessionId: string }>();
  const [searchParams] = useSearchParams();
  const cwd = searchParams.get('cwd') || undefined;
  const program = (searchParams.get('program') || 'claude') as string;
  const navigate = useNavigate();
  const token = useAuthStore((s) => s.token);
  const device = useDeviceStore((s) => s.devices.find((d) => d.id === deviceId));
  const deviceName = device?.name;
  const deviceOnline = device?.online;
  const connect = useTerminalStore((s) => s.connect);
  const sendRawInput = useTerminalStore((s) => s.sendRawInput);
  const sendResize = useTerminalStore((s) => s.sendResize);
  const disconnect = useTerminalStore((s) => s.disconnect);
  const connected = useTerminalStore((s) => s.connected);
  const ws = useTerminalStore((s) => s.ws);
  const error = useTerminalStore((s) => s.error);
  const activeSessionId = useTerminalStore((s) => s.sessionId);
  const terminalRef = useRef<TerminalHandle>(null);
  const terminalSizeRef = useRef<{ cols: number; rows: number } | null>(null);
  const suppressInputRef = useRef(false);
  const sequencesRef = useRef(new Map<string, number>());
  const displayedSessionId = activeSessionId ?? sessionId;
  const isMobile = useIsMobile(900);

  // (Re)attach on session change; store handles same-device fast switching.
  useEffect(() => {
    if (!deviceId || !sessionId || !token) return;
    connect(deviceId, token, sessionId!, cwd, program);
  }, [deviceId, sessionId, token, cwd, program, connect]);

  // New-session flow: once server assigns real session id, sync URL via React Router.
  useEffect(() => {
    if (!deviceId || !sessionId || !activeSessionId) return;
    if (sessionId !== 'new') return;
    const params = new URLSearchParams();
    if (cwd) params.set('cwd', cwd);
    if (program && program !== 'claude') params.set('program', program);
    const qs = params.toString();
    navigate(`/devices/${deviceId}/sessions/${activeSessionId}${qs ? '?' + qs : ''}`, {
      replace: true,
    });
  }, [deviceId, sessionId, activeSessionId, cwd, program, navigate]);

  // Close WS only when leaving terminal page.
  useEffect(() => {
    return () => {
      disconnect();
    };
  }, [disconnect]);

  // Listen for result_chunks and write to terminal
  useEffect(() => {
    if (!ws) return;
    const unsub = ws.on('result_chunk', (payload) => {
      let chunk = payload.chunk;
      const { done, session_id: sid, replay, sequence, data_base64 } = payload;
      if (sid !== displayedSessionId) return;
      if (!replay && sequence !== undefined) {
        if (sequence <= (sequencesRef.current.get(sid) ?? 0)) return;
        sequencesRef.current.set(sid, sequence);
      }
      const term = terminalRef.current;
      if (term && (replay || chunk || data_base64)) {
        if (replay) {
          if (sequence !== undefined) sequencesRef.current.set(sid, sequence);
          suppressInputRef.current = true;
          term.clear();
          chunk = chunk.split('\x1b[6n').join('').split('\x1b[?6n').join('');
          term.write(chunk, () => {
            suppressInputRef.current = false;
          });
        } else if (data_base64) {
          term.write(Uint8Array.from(atob(data_base64), (character) => character.charCodeAt(0)));
        } else {
          term.write(chunk);
        }
      }
      if (done) {
        terminalRef.current?.writeln(`\r\n\x1b[1;33m${t('terminalSessionEnded')}\x1b[0m`);
      }
    });

    const unsubErr = ws.on('error', (payload) => {
      const msg = payload.message;
      terminalRef.current?.writeln(`\r\n\x1b[1;31m${t('terminalErrorPrefix')}: ${msg}\x1b[0m`);
    });

    return () => {
      unsub();
      unsubErr();
    };
  }, [ws, displayedSessionId, t]);

  const handleData = useCallback(
    (data: string) => {
      if (suppressInputRef.current) return;
      if (!connected) return;
      sendRawInput(data);
    },
    [connected, sendRawInput],
  );

  const handleScroll = useCallback(
    (delta: number) => {
      // Send SGR mouse wheel escape sequences to the remote PTY.
      // The CLI program (Claude) uses mouse tracking to handle scrolling,
      // so we simulate mouse wheel events instead of scrolling the local viewport.
      //
      // SGR mouse format: ESC[<{button};{col};{row}M
      //   button 64 = wheel up, button 65 = wheel down
      if (delta === 0 || !connected) return;
      const col = 1;
      const row = 1;
      const steps = Math.ceil(Math.abs(delta));
      const button = delta > 0 ? 64 : 65;
      const seq = `\x1b[<${button};${col};${row}M`.repeat(steps);
      sendRawInput(seq);
    },
    [connected, sendRawInput],
  );

  const handleResize = useCallback(
    (cols: number, rows: number) => {
      terminalSizeRef.current = { cols, rows };
      if (connected) {
        sendResize(cols, rows);
      }
    },
    [connected, sendResize],
  );

  // Once session connects, push the latest known terminal size to PTY.
  useEffect(() => {
    if (!connected) return;
    const size = terminalSizeRef.current;
    if (!size) return;
    sendResize(size.cols, size.rows);
  }, [connected, sendResize]);

  return (
    <div
      style={{ display: 'flex', flexDirection: 'column', height: '100%', minHeight: 0, padding: 0 }}
    >
      <div
        style={{
          display: 'flex',
          alignItems: 'center',
          gap: isMobile ? '0.5rem' : '1rem',
          flexWrap: isMobile ? 'wrap' : 'nowrap',
          padding: isMobile ? '0.65rem 0.75rem' : '0.75rem 1rem',
          background: '#1a1a2e',
          borderBottom: '1px solid #16213e',
          flexShrink: 0,
        }}
      >
        <button
          onClick={() => navigate(`/devices/${deviceId}`)}
          style={{
            background: 'none',
            border: '1px solid #16213e',
            color: '#a0a0a0',
            padding: '0.3rem 0.75rem',
            borderRadius: '4px',
            cursor: 'pointer',
            fontSize: '0.78rem',
            flexShrink: 0,
          }}
        >
          <span className="btn-label">&larr; {t('back')}</span>
        </button>
        <div
          style={{
            display: 'flex',
            alignItems: 'center',
            gap: '0.5rem',
            minWidth: 0,
            flex: 1,
          }}
        >
          <span
            style={{
              color: '#e0e0e0',
              fontSize: '0.9rem',
              overflow: 'hidden',
              textOverflow: 'ellipsis',
              whiteSpace: 'nowrap',
            }}
          >
            {deviceName || deviceId || ''}
          </span>
          {!isMobile && (
            <span style={{ color: '#666', fontSize: '0.8rem' }}>
              {displayedSessionId?.slice(0, 8)}...
            </span>
          )}
          <span
            style={{
              width: '8px',
              height: '8px',
              borderRadius: '50%',
              background: connected && deviceOnline !== false ? '#27ae60' : '#e74c3c',
              display: 'inline-block',
              flexShrink: 0,
            }}
          />
          <span style={{ color: '#666', fontSize: '0.8rem', whiteSpace: 'nowrap' }}>
            {deviceOnline === false
              ? t('deviceOffline')
              : connected
                ? t('connected')
                : error
                  ? t('error')
                  : t('disconnected')}
          </span>
        </div>
        {isMobile && (
          <span
            style={{
              width: '100%',
              color: '#666',
              fontSize: '0.72rem',
              whiteSpace: 'nowrap',
              overflow: 'hidden',
              textOverflow: 'ellipsis',
            }}
          >
            {displayedSessionId ?? ''}
          </span>
        )}
      </div>

      <div
        style={{
          flex: 1,
          minHeight: 0,
          padding: isMobile ? '0.35rem' : '0.5rem',
          overflow: 'hidden',
          position: 'relative',
        }}
      >
        <Terminal
          key={displayedSessionId ?? 'pending'}
          ref={terminalRef}
          onData={handleData}
          onResize={handleResize}
          readOnly={!connected}
        />
        {isMobile && (
          <div
            style={{
              position: 'absolute',
              right: '6px',
              bottom: '6px',
              width: '44px',
              height: '100px',
              borderRadius: '8px',
              background: 'rgba(26,26,46,0.85)',
              border: '1px solid rgba(255,255,255,0.08)',
              backdropFilter: 'blur(4px)',
              WebkitBackdropFilter: 'blur(4px)',
              zIndex: 10,
              opacity: 0.7,
            }}
          >
            <JoystickScroll onScroll={handleScroll} />
          </div>
        )}
      </div>
    </div>
  );
}
