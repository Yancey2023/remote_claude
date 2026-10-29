import { create } from 'zustand';
import { WebSocketClient } from '../api/ws';
import { acquireConnection } from '../api/connection';
import { useDeviceStore } from './deviceStore';
import { useSessionStore } from './sessionStore';
interface TerminalState {
  sessionId: string | null;
  deviceId: string | null;
  connected: boolean;
  wsConnected: boolean;
  ws: WebSocketClient | null;
  error: string | null;
  connect: (
    deviceId: string,
    token: string,
    existingSessionId: string,
    cwd?: string,
    program?: string,
  ) => Promise<void>;
  sendCommand: (cmd: string) => void;
  sendRawInput: (data: string) => void;
  sendResize: (cols: number, rows: number) => void;
  disconnect: () => void;
  setWsConnected: (connected: boolean) => void;
}

let activeToken: string | null = null;
let cleanup: (() => void) | null = null;
let pending: {
  device_id: string;
  cwd: string | null;
  program: string | null;
  request_id: string;
} | null = null;
export const useTerminalStore = create<TerminalState>((set, get) => ({
  sessionId: null,
  deviceId: null,
  connected: false,
  wsConnected: false,
  ws: null,
  error: null,
  connect: async (deviceId, token, existingSessionId, cwd, program) => {
    pending =
      existingSessionId === 'new'
        ? {
            device_id: deviceId,
            cwd: cwd ?? null,
            program: program ?? null,
            request_id: crypto.randomUUID(),
          }
        : null;
    const attach = () => {
      const state = get();
      if (pending) state.ws?.send('create_session', pending);
      else if (state.sessionId) state.ws?.send('attach_session', { session_id: state.sessionId });
    };
    if (
      get().ws &&
      get().deviceId === deviceId &&
      activeToken === token &&
      get().ws?.phase !== 'closed'
    ) {
      set({
        sessionId: existingSessionId === 'new' ? null : existingSessionId,
        connected: false,
        error: null,
      });
      if (get().ws?.phase === 'ready') attach();
      return;
    }
    cleanup?.();
    activeToken = token;
    const lease = acquireConnection(token);
    const ws = lease.client;
    set({
      ws,
      deviceId,
      sessionId: existingSessionId === 'new' ? null : existingSessionId,
      connected: false,
      wsConnected: false,
      error: null,
    });
    const subscriptions = [
      ws.on('session_created', (payload) => {
        if (payload.request_id && payload.request_id !== pending?.request_id) return;
        useSessionStore.getState().addSessionFromWs({
          session_id: payload.session_id,
          device_id: payload.device_id,
          cwd: payload.cwd,
        });
        pending = null;
        set({ sessionId: payload.session_id, connected: true });
      }),
      ws.on('session_attached', (payload) => {
        if (payload.session_id === get().sessionId)
          set({ connected: payload.state !== 'disconnected', error: null });
      }),
      ws.on('session_closed', (payload) => {
        useSessionStore.getState().removeSessionFromWs(payload.session_id);
        if (payload.session_id === get().sessionId) set({ connected: false });
      }),
      ws.on('device_status', (payload) => {
        useDeviceStore.getState().updateDeviceStatus(payload.device_id, payload.online);
        if (get().deviceId !== payload.device_id) return;
        if (!payload.online) set({ connected: false });
        else attach();
      }),
      ws.on('error', (payload) => {
        if (payload.request_id && payload.request_id !== pending?.request_id) return;
        set({ error: payload.message });
      }),
      ws.onStatus((ready) => {
        set({ wsConnected: ready, ...(ready ? {} : { connected: false }) });
      }),
      ws.onReady(attach),
    ];
    cleanup = () => {
      subscriptions.forEach((unsubscribe) => unsubscribe());
      lease.release();
    };
  },
  sendCommand: (command) => {
    const s = get();
    if (s.connected && s.sessionId) s.ws?.send('command', { session_id: s.sessionId, command });
  },
  sendRawInput: (data) => {
    const s = get();
    if (s.connected && s.sessionId)
      s.ws?.send('terminal_input', { session_id: s.sessionId, data, cwd: null, program: null });
  },
  sendResize: (cols, rows) => {
    const s = get();
    if (s.connected && s.sessionId)
      s.ws?.send('terminal_resize', { session_id: s.sessionId, cols, rows });
  },
  disconnect: () => {
    cleanup?.();
    cleanup = null;
    pending = null;
    activeToken = null;
    set({
      sessionId: null,
      deviceId: null,
      connected: false,
      wsConnected: false,
      ws: null,
      error: null,
    });
  },
  setWsConnected: (connected) => set({ wsConnected: connected }),
}));
