import { z } from 'zod';
import type { WebEvent } from '@remote-claude/shared-types';

const id = z.string().min(1).max(256);
const optionalString = z
  .string()
  .nullish()
  .transform((value) => value ?? undefined);
const schemas: Record<WebEvent['type'], z.ZodType> = {
  auth_ok: z.object({ connection_id: id, protocol_version: z.number().int().positive() }),
  session_created: z.object({
    session_id: id,
    device_id: id,
    cwd: optionalString,
    program: optionalString,
    request_id: optionalString,
  }),
  session_attached: z.object({
    session_id: id,
    state: z.enum(['starting', 'running', 'disconnected', 'exited', 'closed']).optional(),
  }),
  result_chunk: z.object({
    session_id: id,
    chunk: z.string(),
    done: z.boolean(),
    replay: z
      .boolean()
      .nullish()
      .transform((v) => v ?? undefined),
    sequence: z
      .number()
      .int()
      .nonnegative()
      .nullish()
      .transform((v) => v ?? undefined),
    data_base64: optionalString,
  }),
  session_closed: z.object({ session_id: id }),
  device_status: z.object({ device_id: id, online: z.boolean() }),
  directory_list: z.object({
    request_id: id,
    path: z.string(),
    entries: z.array(
      z.object({
        name: z.string(),
        is_dir: z.boolean(),
        size: z.number().nonnegative().optional(),
      }),
    ),
    error: optionalString,
  }),
  error: z.object({
    code: z.string(),
    message: z.string(),
    session_id: optionalString,
    request_id: optionalString,
  }),
};

export function parseWebEvent(raw: unknown): WebEvent {
  const envelope = z.object({ type: z.string(), payload: z.unknown() }).parse(raw);
  const schema = schemas[envelope.type as WebEvent['type']];
  if (!schema) throw new Error(`Unknown server event: ${envelope.type}`);
  return { type: envelope.type, payload: schema.parse(envelope.payload) } as WebEvent;
}
