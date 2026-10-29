import { mkdtemp, mkdir, writeFile, rm, realpath } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve, sep } from 'node:path';
import { spawn } from 'node:child_process';
const prefix = join(tmpdir(), 'remote-claude-e2e-');
const dir = await mkdtemp(prefix);
await mkdir(join(dir, 'downloads'));
await writeFile(
  join(dir, 'downloads', 'remote-claude-desktop-client-v1.2.2-linux-x64'),
  'fixture-client',
);
const child = spawn(
  resolve('../../target/debug/remote-claude-server' + (process.platform === 'win32' ? '.exe' : '')),
  [],
  {
    cwd: dir,
    windowsHide: true,
    stdio: 'inherit',
    env: {
      ...process.env,
      CONFIG_PATH: join(dir, 'server.toml'),
      DATABASE_URL: 'sqlite::memory:',
      HOST: '127.0.0.1',
      PORT: '18089',
      ADMIN_USER: 'e2e-admin',
      ADMIN_PASS: 'test-browser-password',
      JWT_SECRET: 'e2e-only-secret',
      DOWNLOADS_DIR: join(dir, 'downloads'),
      RUST_LOG: 'error',
    },
  },
);
let stopping = false;
async function stop() {
  if (stopping) return;
  stopping = true;
  child.kill();
  await new Promise((resolve) => child.once('exit', resolve));
  const target = await realpath(dir);
  const parent = await realpath(tmpdir());
  if (target.startsWith(parent + sep) && target.startsWith(resolve(prefix)))
    await rm(target, { recursive: true, force: true });
  process.exit(0);
}
process.on('SIGINT', stop);
process.on('SIGTERM', stop);
child.on('error', (error) => {
  console.error(error);
  process.exit(1);
});
child.on('exit', (code) => {
  if (!stopping) process.exit(code ?? 1);
});
