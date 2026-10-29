import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import { WebSocketClient } from './ws';
import { acquireConnection, resetConnections } from './connection';
import { parseWebEvent } from './messages';
class Socket {
  static OPEN = 1;
  static sockets: Socket[] = [];
  readyState = 1;
  onopen: (() => void) | null = null;
  onclose: (() => void) | null = null;
  onmessage: ((event: { data: string }) => void) | null = null;
  onerror: (() => void) | null = null;
  send = vi.fn();
  close = vi.fn(() => this.onclose?.());
  constructor(public url: string) {
    Socket.sockets.push(this);
  }
  event(type: string, payload: unknown) {
    this.onmessage?.({ data: JSON.stringify({ type, payload }) });
  }
}
beforeEach(() => {
  vi.useFakeTimers();
  Socket.sockets = [];
  vi.stubGlobal('WebSocket', Socket);
});
afterEach(() => {
  resetConnections();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});
function connected() {
  const client = new WebSocketClient('/ws/web', 'test-token');
  client.connect();
  const socket = Socket.sockets[Socket.sockets.length - 1]!;
  socket.onopen?.();
  return { client, socket };
}
describe('authenticated shared connections', () => {
  it('waits for auth_ok before sending commands or reporting ready', () => {
    const { client, socket } = connected();
    const ready = vi.fn();
    client.onReady(ready);
    expect(client.phase).toBe('authenticating');
    expect(client.send('close_session', { session_id: 's' })).toBe(false);
    expect(socket.send).toHaveBeenCalledWith(
      JSON.stringify({ type: 'auth', payload: { token: 'test-token' } }),
    );
    socket.event('auth_ok', { connection_id: 'tab', protocol_version: 2 });
    expect(ready).toHaveBeenCalledOnce();
    expect(client.send('close_session', { session_id: 's' })).toBe(true);
    client.disconnect();
  });
  it('ignores malformed payloads and stops retrying rejected credentials', () => {
    const { client, socket } = connected();
    const chunks = vi.fn();
    client.on('result_chunk', chunks);
    socket.event('result_chunk', { session_id: 's', chunk: 27, done: false });
    expect(chunks).not.toHaveBeenCalled();
    socket.event('error', { code: 'ERR_UNAUTHORIZED', message: 'expired' });
    expect(client.phase).toBe('closed');
    vi.runAllTimers();
    expect(Socket.sockets).toHaveLength(1);
  });
  it('reconnects and ignores callbacks from a stale socket', () => {
    const { client, socket } = connected();
    socket.event('auth_ok', { connection_id: 'first', protocol_version: 2 });
    socket.onclose?.();
    vi.advanceTimersByTime(2000);
    const next = Socket.sockets[Socket.sockets.length - 1]!;
    next.onopen?.();
    next.event('auth_ok', { connection_id: 'second', protocol_version: 2 });
    socket.onclose?.();
    expect(client.phase).toBe('ready');
    client.disconnect();
    vi.runAllTimers();
    expect(Socket.sockets).toHaveLength(2);
  });
  it('keeps a shared socket alive until the last consumer releases it', () => {
    const terminal = acquireConnection('token');
    const directory = acquireConnection('token');
    expect(terminal.client).toBe(directory.client);
    expect(Socket.sockets).toHaveLength(1);
    terminal.release();
    expect(Socket.sockets[0].close).not.toHaveBeenCalled();
    directory.release();
    expect(Socket.sockets[0].close).toHaveBeenCalledOnce();
    directory.release();
    expect(Socket.sockets[0].close).toHaveBeenCalledOnce();
  });
  it('a stale lease cannot remove a newly authenticated connection', () => {
    const stale = acquireConnection('token');
    resetConnections();
    const current = acquireConnection('token');
    stale.release();
    const peer = acquireConnection('token');
    expect(peer.client).toBe(current.client);
    peer.release();
    current.release();
  });
  it('validates discriminated events and normalizes optional legacy nulls', () => {
    expect(
      parseWebEvent({
        type: 'session_created',
        payload: { session_id: 's', device_id: 'd', cwd: null },
      }),
    ).toEqual({
      type: 'session_created',
      payload: { session_id: 's', device_id: 'd', cwd: undefined },
    });
    expect(() =>
      parseWebEvent({
        type: 'directory_list',
        payload: { request_id: 'r', path: '/', entries: [{ name: 'file', is_dir: 'yes' }] },
      }),
    ).toThrow();
    expect(() => parseWebEvent({ type: 'unrecognized', payload: {} })).toThrow();
  });
});
