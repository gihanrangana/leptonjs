/**
 * `NativeModule` backed by the host process instead of the addon.
 *
 * The host starts Node and owns the windows. This sends it commands over a
 * loopback connection and passes its events to the window listeners.
 */

import { connect } from 'node:net';
import { HOST_EVENT_KINDS, type HostCommand, parseHostEvent, serializeCommand } from './protocol';
import { type NativeModule, WindowEventKind, type WindowEventListener } from './types';

export const createHostClient = (port: number, token: string): NativeModule => {
    const listeners = new Map<number, WindowEventListener>();
    const socket = connect(port, '127.0.0.1');
    let nextId = 1;
    let connected = true;
    let buffered = '';

    // Like the addon, only keep Node running while there is a window to hear from.
    const releaseWhenIdle = (): void => {
        if (listeners.size === 0) socket.unref();
    };

    const send = (command: HostCommand): void => {
        if (connected) socket.write(serializeCommand(command));
    };

    const receive = (line: string): void => {
        const event = parseHostEvent(line);
        if (!event) return;

        const listener = listeners.get(event.id);
        if (!listener) return;

        // The window is gone after `closed`, and never existed after `error`.
        if (event.type !== 'created') listeners.delete(event.id);
        releaseWhenIdle();

        const kind = WindowEventKind[HOST_EVENT_KINDS[event.type]];
        listener(
            event.type === 'error'
                ? { id: event.id, kind, message: event.message }
                : { id: event.id, kind },
        );
    };

    // Written before the connection opens. Node holds it and sends it first.
    socket.write(`${token}\n`);
    socket.setEncoding('utf8');
    releaseWhenIdle();

    socket.on('data', (chunk) => {
        const lines = `${buffered}${chunk}`.split('\n');
        buffered = lines.pop() ?? '';
        for (const line of lines) receive(line);
    });

    socket.on('error', (error) => {
        process.stderr.write(`lepton: lost the window host: ${error.message}\n`);
    });

    // Without the host there are no windows, so report them all closed.
    socket.on('close', () => {
        connected = false;
        const open = [...listeners];
        listeners.clear();
        for (const [id, listener] of open) listener({ id, kind: WindowEventKind.Closed });
    });

    return {
        createWindow(url, title, initScript, options, onEvent) {
            const id = nextId++;
            if (!connected) {
                queueMicrotask(() =>
                    onEvent({ id, kind: WindowEventKind.Error, message: 'window host is gone' }),
                );
                return id;
            }

            listeners.set(id, onEvent);
            socket.ref();
            send({ type: 'create', id, url, title, initScript, options });
            return id;
        },
        showWindow: (id) => send({ type: 'show', id }),
        closeWindow: (id) => send({ type: 'close', id }),
        openDevTools: (id) => send({ type: 'openDevTools', id }),
        reloadWindow: (id) => send({ type: 'reload', id }),
        // The host sets the app id for itself before it starts Node.
        setAppUserModelId: () => {},
        quit: () => send({ type: 'quit' }),
    };
};
