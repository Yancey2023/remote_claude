# Remote Control Claude Code

通过 WebSocket/REST 远程控制 [Claude Code](https://claude.ai/code) CLI 的中转系统。系统由 Rust 服务端、Rust 桌面客户端和 React Web UI 组成。

## 架构

```text
Web UI (React) <-- REST/WS --> remote-claude-server (Rust/Axum/SQLite)
                                      ^
                                      | WS
                                      v
                              remote-claude-client (Rust) --> Claude CLI
```

- **server**：用户鉴权、设备管理、会话路由和结果转发。
- **client**：连接服务端，在本机启动并管理 Claude CLI。
- **web-ui**：浏览器端设备管理、终端会话和实时输出。

## 界面预览

<table>
  <tr>
    <td width="70%"><img src="screenshots/web-ui-desktop.png" alt="Web UI 电脑界面" width="100%"></td>
    <td width="30%"><img src="screenshots/web-ui-mobile.png" alt="Web UI 手机界面" width="57%"></td>
  </tr>
</table>

## 快速开始

```bash
# 1. 启动服务端
cd apps/server
ADMIN_USER=admin ADMIN_PASS=admin123 JWT_SECRET=change-me cargo run

# 2. 启动客户端（CLIENT_TOKEN 可从管理 API 获取）
cd ../client
CLIENT_TOKEN=<token> SERVER_URL=ws://127.0.0.1:8080/ws/client cargo run

# 3. 启动 Web UI
cd ../web
pnpm install
pnpm dev
```

Web UI 默认地址为 `http://localhost:5173`，开发代理连接 `localhost:8080`。客户端首次启动时会先提示输入设备名，再输入客户端令牌，并保存配置供下次启动使用。已通过配置或环境变量提供的字段会跳过提示；设备 ID 自动生成。

### 在其他设备上安装客户端

在 Web UI 的「下载客户端」页面选择目标系统和架构，复制命令到目标设备的终端执行（Windows 使用 PowerShell，Linux/macOS 使用 Shell）。命令会下载到当前目录并启动客户端，首次启动时连接当前部署的服务器，按提示输入设备名称和从「设备」页面生成的客户端令牌。已有配置文件的服务器地址优先于命令中的环境变量。

安装包下载无需网页登录，也不需要把登录 JWT 放进命令；设备连接仍需客户端令牌。服务端的 `downloads_dir` 是公开发布目录，请仅放置可公开分发的客户端文件。

配置默认保存在用户的系统配置目录。可以用 `remote-claude-client init` 单独完成设置，用 `remote-claude-client config` 查看配置位置（令牌隐藏），用 `remote-claude-client init --reset` 重新输入名称和令牌。旧版配置会在首次运行时自动迁移并保留设备 ID。

## Docker

```bash
docker pull yanceyawa/remote-claude
docker run -d --name remote-claude -p 8080:8080 \
  -e ADMIN_USER=admin -e ADMIN_PASS=change-me -e JWT_SECRET=change-me \
  -v claude-config:/app/config -v claude-data:/app/data \
  -v claude-downloads:/app/downloads \
  yanceyawa/remote-claude
```

详见 [部署指南](doc/deployment.md)。生产环境请替换示例凭据并使用 TLS。

## 文档

- [开发指南](doc/development.md)
- [配置说明](doc/configuration.md)
- [部署指南](doc/deployment.md)
- [REST 与 WebSocket 协议](doc/protocol.md)
- [架构说明](doc/architecture.md)
- [重构实施记录](doc/refactoring.md)
- [完整文档索引](doc/README.md)
- [变更记录](CHANGELOG.md)

## 测试

```bash
cd apps/server && cargo test
cd apps/client && cargo test
cd apps/web && pnpm test
```

## 技术栈

Rust、Axum、Tokio、sqlx、tokio-tungstenite、React、TypeScript、Vite、xterm.js、SQLite、Docker 和 Argon2。
