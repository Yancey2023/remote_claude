import { test, expect, type BrowserContext } from '@playwright/test';
const api = 'http://127.0.0.1:18089';
async function login(context: BrowserContext) {
  const response = await context.request.post(api + '/api/auth/login', {
    data: { username: 'e2e-admin', password: 'test-browser-password' },
  });
  expect(response.ok()).toBeTruthy();
  return response.json();
}
function waitMessage(socket: WebSocket, type: string): Promise<any> {
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error('Timed out waiting for ' + type)), 8000);
    const listen = (event: MessageEvent) => {
      const msg = JSON.parse(String(event.data));
      if (msg.type === type) {
        clearTimeout(timer);
        socket.removeEventListener('message', listen);
        resolve(msg.payload);
      }
    };
    socket.addEventListener('message', listen);
  });
}
async function device(context: BrowserContext) {
  const tokenResponse = await context.request.post(api + '/api/tokens');
  const { token } = await tokenResponse.json();
  const socket = new WebSocket('ws://127.0.0.1:18089/ws/client');
  await new Promise((resolve) => socket.addEventListener('open', resolve, { once: true }));
  const registered = waitMessage(socket, 'registered');
  socket.send(
    JSON.stringify({
      type: 'register',
      payload: {
        token,
        name: 'Browser fixture',
        version: 'test',
        device_id: crypto.randomUUID(),
        protocol_version: 2,
      },
    }),
  );
  const { device_id } = await registered;
  const inputs: any[] = [];
  socket.addEventListener('message', (event) => {
    const msg = JSON.parse(String(event.data));
    if (msg.type === 'terminal_input') inputs.push(msg.payload);
    if (msg.type === 'list_directory')
      socket.send(
        JSON.stringify({
          type: 'directory_list',
          payload: {
            request_id: msg.payload.request_id,
            path: msg.payload.path || '/',
            entries: [{ name: 'fixture-folder', is_dir: true }],
          },
        }),
      );
  });
  return { socket, device_id, inputs };
}
test('anonymous downloads work and protected APIs reject unauthenticated requests', async ({
  request,
  page,
}) => {
  expect((await request.get(api + '/api/devices')).status()).toBe(401);
  const list = await (await request.get(api + '/api/downloads')).json();
  expect(list.files).toHaveLength(1);
  const file = await request.get(api + '/api/downloads/' + list.files[0].filename);
  expect(await file.text()).toBe('fixture-client');
  await page.goto('/login');
  await expect(page.locator('input[type=password]')).toBeVisible();
});
test('two browser tabs share a live session through reconnect and ordered output', async ({
  context,
  page,
}) => {
  await login(context);
  const client = await device(context);
  const created = await context.request.post(api + '/api/sessions', {
    data: { device_id: client.device_id, cwd: null, program: 'bash' },
  });
  expect(created.ok()).toBeTruthy();
  const { session_id } = await created.json();
  const route = '/devices/' + client.device_id + '/sessions/' + session_id;
  await page.addInitScript(() => localStorage.setItem('remote-claude-locale', 'en'));
  await page.goto(route);
  const second = await context.newPage();
  await second.addInitScript(() => {
    const NativeSocket = window.WebSocket;
    (window as any).__testSockets = [];
    window.WebSocket = class extends NativeSocket {
      constructor(url: string | URL, protocols?: string | string[]) {
        super(url, protocols);
        (window as any).__testSockets.push(this);
      }
    };
  });
  await second.goto(route);
  await expect(page.getByText(/^(Connected|已连接)$/)).toBeVisible();
  await expect(second.getByText(/^(Connected|已连接)$/)).toBeVisible();
  const chunks: any[] = [];
  second.on('websocket', (socket) =>
    socket.on('framereceived', (event) => {
      try {
        const msg = JSON.parse(String(event.payload));
        if (msg.type === 'result_chunk') chunks.push(msg.payload);
      } catch {}
    }),
  );
  // Reload exercises cookie restoration, a new connection ID, attach and replay.
  await second.reload();
  await expect(second.getByText(/^(Connected|已连接)$/)).toBeVisible();
  await page.close();
  await second.locator('.xterm-helper-textarea').focus();
  await second.keyboard.type('echo browser-input');
  await expect
    .poll(() => client.inputs.map((p) => p.data).join(''))
    .toContain('echo browser-input');
  await second.evaluate(() => {
    const sockets: WebSocket[] = (window as any).__testSockets;
    const active = sockets.filter(
      (socket) => socket.readyState === WebSocket.OPEN && socket.url.includes('/ws/web'),
    );
    if (active.length !== 1) throw new Error('Expected one shared active browser connection');
    active[0].close();
  });
  await expect(second.getByText(/^(Connected|已连接)$/)).not.toBeVisible();
  await expect(second.getByText(/^(Connected|已连接)$/)).toBeVisible();
  const ack = waitMessage(client.socket, 'result_ack');
  client.socket.send(
    JSON.stringify({
      type: 'result_chunk',
      payload: {
        session_id,
        chunk: '中文🙂\r\n',
        data_base64: Buffer.from('中文🙂\r\n').toString('base64'),
        sequence: 1,
        done: false,
      },
    }),
  );
  expect((await ack).sequence).toBe(1);
  await expect
    .poll(() => chunks.some((p) => p.sequence === 1 && p.chunk === '中文🙂\r\n'))
    .toBeTruthy();
  const exitAck = waitMessage(client.socket, 'result_ack');
  client.socket.send(
    JSON.stringify({
      type: 'result_chunk',
      payload: { session_id, chunk: '', sequence: 2, done: true },
    }),
  );
  await exitAck;
  await expect(second.getByText(/^(Disconnected|未连接|已断开)$/)).toBeVisible();
  expect(
    (await (await context.request.get(api + '/api/sessions')).json()).some(
      (s: any) => s.id === session_id,
    ),
  ).toBeFalsy();
  client.socket.close();
});
test('concurrent directory dialogs receive their own response', async ({ context, page }) => {
  await login(context);
  const client = await device(context);
  const second = await context.newPage();
  for (const tab of [page, second]) {
    await tab.goto('/devices/' + client.device_id + '?new=1');
    await tab.getByRole('button', { name: /Browse|浏览/ }).click();
    await expect(tab.getByText('fixture-folder', { exact: true })).toBeVisible();
  }
  await page.close();
  await expect(second.getByText('fixture-folder', { exact: true })).toBeVisible();
  client.socket.close();
});

test('disabling a user closes existing browser connections and rejects reauthentication', async ({
  browser,
  context,
}) => {
  await login(context);
  const created = await context.request.post(api + '/api/admin/users', {
    data: { username: 'disable-fixture', password: 'test-user-password' },
  });
  expect(created.ok()).toBeTruthy();
  const user = await created.json();
  const userContext = await browser.newContext({ baseURL: 'http://127.0.0.1:15173' });
  await userContext.request.post(api + '/api/auth/login', {
    data: { username: 'disable-fixture', password: 'test-user-password' },
  });
  const client = await device(userContext);
  const response = await userContext.request.post(api + '/api/sessions', {
    data: { device_id: client.device_id, cwd: null, program: 'bash' },
  });
  const { session_id } = await response.json();
  const page = await userContext.newPage();
  await page.goto('/devices/' + client.device_id + '/sessions/' + session_id);
  await expect(page.getByText(/^(Connected|已连接)$/)).toBeVisible();
  expect(
    (
      await context.request.patch(api + '/api/admin/users/' + user.id + '/status', {
        data: { enabled: false },
      })
    ).ok(),
  ).toBeTruthy();
  await expect(page.getByText('authentication failed', { exact: true })).toBeVisible({
    timeout: 10000,
  });
  expect((await userContext.request.get(api + '/api/devices')).status()).toBe(403);
  client.socket.close();
  await userContext.close();
});

test('a process that exits immediately still exposes its assigned session ID', async ({
  context,
  page,
}) => {
  await login(context);
  const client = await device(context);
  let exited = '';
  client.socket.addEventListener('message', (event) => {
    const message = JSON.parse(String(event.data));
    if (message.type === 'terminal_input' && !exited) {
      exited = message.payload.session_id;
      client.socket.send(
        JSON.stringify({
          type: 'result_chunk',
          payload: { session_id: exited, chunk: 'fixture completed', sequence: 1, done: true },
        }),
      );
    }
  });
  await page.goto('/devices/' + client.device_id + '/sessions/new?program=bash');
  await expect.poll(() => exited).not.toBe('');
  await expect(page).toHaveURL(new RegExp('/sessions/' + exited));
  await expect(page.getByText(/^(Connected|已连接)$/)).not.toBeVisible();
  await expect
    .poll(async () =>
      (await (await context.request.get(api + '/api/sessions')).json()).some(
        (session: any) => session.id === exited,
      ),
    )
    .toBeFalsy();
  client.socket.close();
});
