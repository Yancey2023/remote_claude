import { getConfig } from '../config';
import type { WebEvent, WebRequest } from '@remote-claude/shared-types';
import { parseWebEvent } from './messages';
export type ConnectionPhase = 'connecting' | 'authenticating' | 'ready' | 'reconnecting' | 'closed';
type Payload<T extends WebEvent['type']> = Extract<WebEvent, { type: T }>['payload'];
type Handler = (payload: never) => void;
export class WebSocketClient {
  private ws: WebSocket | null = null;
  private handlers = new Map<string, Set<Handler>>();
  private statuses = new Set<(ready: boolean) => void>();
  private readyHandlers = new Set<() => void>();
  private timer: ReturnType<typeof setTimeout> | null = null;
  private authTimer: ReturnType<typeof setTimeout> | null = null;
  private stopped = true;
  private delay = getConfig().wsReconnectDelayMs;
  phase: ConnectionPhase = 'closed';
  constructor(
    private url: string,
    private token: string,
  ) {}
  connect(onReady?: () => void) {
    if (onReady) this.onReady(onReady);
    if (!this.stopped) return;
    this.stopped = false;
    this.open();
  }
  onReady(handler: () => void) {
    this.readyHandlers.add(handler);
    if (this.phase === 'ready')
      queueMicrotask(() => {
        if (this.readyHandlers.has(handler)) handler();
      });
    return () => {
      this.readyHandlers.delete(handler);
    };
  }
  private open() {
    if (this.stopped) return;
    this.phase = 'connecting';
    const url = new URL(this.url, window.location.href);
    url.protocol = url.protocol === 'https:' || url.protocol === 'wss:' ? 'wss:' : 'ws:';
    const socket = new WebSocket(url.href);
    this.ws = socket;
    socket.onopen = () => {
      if (this.ws !== socket || this.stopped) return;
      this.phase = 'authenticating';
      socket.send(JSON.stringify({ type: 'auth', payload: { token: this.token } }));
      this.authTimer = setTimeout(() => socket.close(), 10_000);
    };
    socket.onmessage = (event) => {
      if (this.ws !== socket || this.stopped) return;
      let message: WebEvent;
      try {
        message = parseWebEvent(JSON.parse(event.data));
      } catch {
        return;
      }
      if (message.type === 'auth_ok') {
        if (this.authTimer) clearTimeout(this.authTimer);
        this.phase = 'ready';
        this.delay = getConfig().wsReconnectDelayMs;
        this.statuses.forEach((handler) => handler(true));
        this.readyHandlers.forEach((handler) => handler());
      }
      if (message.type === 'error' && this.phase === 'authenticating') {
        this.handlers.get('error')?.forEach((handler) => handler(message.payload as never));
        this.disconnect();
        return;
      }
      this.handlers.get(message.type)?.forEach((handler) => handler(message.payload as never));
    };
    socket.onclose = () => {
      if (this.ws !== socket) return;
      if (this.authTimer) clearTimeout(this.authTimer);
      this.ws = null;
      this.statuses.forEach((handler) => handler(false));
      if (this.stopped) return;
      this.phase = 'reconnecting';
      this.timer = setTimeout(() => this.open(), this.delay * (0.75 + Math.random() / 2));
      this.delay = Math.min(this.delay * 2, getConfig().wsMaxReconnectDelayMs);
    };
    socket.onerror = () => {};
  }
  disconnect() {
    this.stopped = true;
    this.phase = 'closed';
    if (this.timer) clearTimeout(this.timer);
    if (this.authTimer) clearTimeout(this.authTimer);
    const socket = this.ws;
    this.ws = null;
    socket?.close();
    this.statuses.forEach((handler) => handler(false));
  }
  send<T extends WebRequest['type']>(
    type: T,
    payload: Extract<WebRequest, { type: T }>['payload'],
  ): boolean {
    if (this.phase !== 'ready' || this.ws?.readyState !== WebSocket.OPEN) return false;
    this.ws.send(JSON.stringify({ type, payload }));
    return true;
  }
  on<T extends WebEvent['type']>(type: T, handler: (payload: Payload<T>) => void) {
    if (!this.handlers.has(type)) this.handlers.set(type, new Set());
    this.handlers.get(type)!.add(handler as Handler);
    return () => {
      this.handlers.get(type)?.delete(handler as Handler);
    };
  }
  onStatus(handler: (ready: boolean) => void) {
    this.statuses.add(handler);
    return () => {
      this.statuses.delete(handler);
    };
  }
}
