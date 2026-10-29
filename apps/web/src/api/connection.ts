import { WebSocketClient } from './ws';
import { getConfig } from '../config';
const connections = new Map<string, { client: WebSocketClient; references: number }>();

export function acquireConnection(token: string) {
  let entry = connections.get(token);
  if (!entry) {
    entry = { client: new WebSocketClient(getConfig().wsBaseUrl, token), references: 0 };
    connections.set(token, entry);
  }
  entry.references++;
  entry.client.connect();
  let released = false;
  return {
    client: entry.client,
    release: () => {
      if (released) return;
      released = true;
      if (--entry.references === 0) {
        entry.client.disconnect();
        if (connections.get(token) === entry) connections.delete(token);
      }
    },
  };
}

export function resetConnections() {
  connections.forEach((entry) => entry.client.disconnect());
  connections.clear();
}
