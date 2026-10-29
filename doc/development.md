# 开发指南

## 项目结构

```text
apps/server/             Rust 中转服务器（axum + tokio + sqlx）
apps/client/             Rust 电脑客户端（tokio-tungstenite）
apps/web/                React + TypeScript + Vite + xterm.js
package/protocol/        Rust 协议和 TS 生成器
package/shared-types/    生成的 TypeScript 类型
Dockerfile               多阶段构建文件
.github/workflows/       CI/CD 工作流
doc/                     项目文档
```

## 本地启动

项目固定使用 Rust 1.99.1（`rust-toolchain.toml`）、Node 26.12.1（`.node-version`）和 pnpm 12.15.0（根 `package.json` 的 `packageManager`）。使用 rustup 和相应的 Node 版本管理器安装工具链；pnpm 安装时遵循项目版本。依赖安装使用 npm 官方 registry，CI 通过锁文件复现版本。

完整版本清单、兼容性限制和验证结果见 [依赖升级记录](dependencies.md)。

服务器：

```bash
cd apps/server
ADMIN_USER=admin ADMIN_PASS=admin123 JWT_SECRET=change-me cargo run
```

客户端需要先通过管理员 API 生成令牌：

```bash
cd apps/client
CLIENT_TOKEN=<token> SERVER_URL=ws://127.0.0.1:8080/ws/client cargo run
```

Web 前端：

```bash
cd apps/web
pnpm install
pnpm dev
```

开发服务器默认在 `http://localhost:5173`，并将 `/api`、`/ws` 代理到 `localhost:8080`。

## 测试

```bash
cd apps/server && cargo test
cd apps/client && cargo test
cd apps/web && pnpm test
```

前端单文件测试：`pnpm test -- src/api/client.test.ts`；监听模式：`pnpm test:watch`。

测试应覆盖核心数据结构、鉴权、存储 CRUD、消息序列化；WebSocket handler 至少覆盖 happy path。Rust 测试以内联 `#[cfg(test)]` 模块为主，TypeScript 测试使用 Vitest，文件名为 `*.test.ts` 或 `*.test.tsx`。

## 开发约定

- 代码变更同步更新相关文档和单元测试。
- 修改完成后先运行受影响项目的测试，再运行必要的全量检查。
- 保持接口、配置字段和协议文档与实现一致。
- 提交信息使用清晰的 Conventional Commits 格式。

## 协议与浏览器回归

在仓库根目录运行：

```bash
cargo test --workspace --locked
cargo run --locked -p remote-claude-protocol --bin export -- --check
pnpm --filter @remote-claude/client test
pnpm build
cargo build --locked -p remote-claude-server
pnpm --filter @remote-claude/client exec playwright install chromium
pnpm --filter @remote-claude/client test:e2e
```

浏览器测试自动启动 `127.0.0.1:18089` 的内存数据库服务器和 `127.0.0.1:15173` 的前端，使用临时凭据和模拟设备，不需要真实 Claude。端口占用时拒绝复用现有服务。Linux CI 用 `playwright install --with-deps chromium` 安装浏览器系统依赖。Windows PTY 测试只运行 `cmd.exe` 回显，模拟光标位置应答并检查 EOF，不启动实际 AI 工具。

改动协议后先生成再检查 TS；不要手改 generated.ts。手写前端代码使用项目固定的 Prettier，Rust 使用 `cargo fmt --all`。新数据库变更增加迁移文件，不改已发布迁移的校验和。
