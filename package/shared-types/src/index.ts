export type * from './generated';
export interface WsMessage { type: string; payload: Record<string, unknown>; }
