/**
 * Messages between Node and the native host process that owns the window loop.
 *
 * Each message is one JSON object on its own line. Node sends commands and the
 * host sends events back. Node assigns window ids, so `createWindow` can return
 * one without waiting for the host.
 */

import type { NativeWindowOptions, WindowEventKind } from './types';

export type HostCommand =
    | {
          type: 'create';
          id: number;
          url: string;
          title: string;
          initScript: string | null;
          options: NativeWindowOptions;
      }
    | { type: 'show' | 'close' | 'reload' | 'openDevTools'; id: number }
    | { type: 'quit' };

export type HostEvent =
    | { type: 'created' | 'closed'; id: number }
    | { type: 'error'; id: number; message: string };

/** Maps each wire event to the kind that window listeners already receive. */
export const HOST_EVENT_KINDS: Record<HostEvent['type'], keyof typeof WindowEventKind> = {
    created: 'Created',
    closed: 'Closed',
    error: 'Error',
};

export const serializeCommand = (command: HostCommand): string => `${JSON.stringify(command)}\n`;

/** Returns `null` for a line that is not a valid host event. */
export const parseHostEvent = (line: string): HostEvent | null => {
    let raw: unknown;
    try {
        raw = JSON.parse(line);
    } catch {
        return null;
    }

    if (!raw || typeof raw !== 'object') return null;
    const { type, id, message } = raw as Record<string, unknown>;
    if (typeof id !== 'number' || !Number.isInteger(id)) return null;

    if (type === 'created' || type === 'closed') return { type, id };
    if (type === 'error' && typeof message === 'string') return { type, id, message };
    return null;
};
