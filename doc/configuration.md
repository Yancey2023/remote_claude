# 配置说明

所有 Rust 程序采用配置文件优先策略：先读取配置文件，缺失字段再读取环境变量；环境变量提供初始值后会自动保存到配置文件。可用 `CONFIG_PATH` 覆盖配置文件路径。

## 服务器

配置文件：`{exe_dir}/config/remote-claude-server.toml`。

```toml
admin_user = "admin"
admin_pass = "admin123"
jwt_secret = "change-me"
database_url = "sqlite:data.db?mode=rwc"
host = "0.0.0.0"
port = 8080
jwt_expiry_hours = 24
heartbeat_interval_secs = 15
heartbeat_timeout_secs = 30
downloads_dir = "./downloads"
```

| 字段 | 环境变量 | 默认值 |
|---|---|---|
| `admin_user` | `ADMIN_USER` | `admin` |
| `admin_pass` | `ADMIN_PASS` | `admin123` |
| `jwt_secret` | `JWT_SECRET` | 首次运行生成随机值并持久化 |
| `host` | `HOST` | `0.0.0.0` |
| `port` | `PORT` | `8080` |
| `database_url` | `DATABASE_URL` | `sqlite:data.db?mode=rwc` |
| `heartbeat_interval_secs` | `HEARTBEAT_INTERVAL_SECS` | `15` |
| `heartbeat_timeout_secs` | `HEARTBEAT_TIMEOUT_SECS` | `30` |
| `downloads_dir` | `DOWNLOADS_DIR` | `./downloads` |

生产环境必须替换管理员密码和 JWT 密钥，并持久化配置、数据库和下载目录。

## 客户端

默认使用平台用户配置目录（由 `directories::ProjectDirs` 解析），不再要求程序安装目录可写。例如 Windows 为 `%APPDATA%\remote-claude\remote-claude\config\remote-claude-client.toml`，Linux 为 `$XDG_CONFIG_HOME/remote-claude/remote-claude-client.toml`（缺省 `~/.config`），macOS 为 `~/Library/Application Support/cn.remote-claude.remote-claude/remote-claude-client.toml`。可用 `remote-claude-client config` 查看实际路径，或用 `--config` / `CONFIG_PATH` 指定。

新路径不存在且没有显式指定配置路径时，自动从可执行文件旁的 `config/remote-claude-client.toml` 或 `config/desktop-client.toml` 复制配置；保留设备 ID、令牌和原文件。

```toml
server_url = "ws://127.0.0.1:8080/ws/client"
device_name = "my-pc"
max_retry_delay_secs = 60
```

| 字段 | 环境变量 | 默认值 |
|---|---|---|
| `server_url` | `SERVER_URL` | `wss://www.yanceymc.cn/remote_claude/ws/client` |
| `client_token` | `CLIENT_TOKEN` | 首次启动时交互输入 |
| `device_name` | `DEVICE_NAME` | 首次启动时先交互输入设备名 |
| `device_id` | 无 | 自动生成 UUID 并保存，无需手动输入 |
| `client_version` | 无 | 编译时包版本，不使用配置中的历史值 |
| `max_retry_delay_secs` | `MAX_RETRY_DELAY_SECS` | `60` |

首次启动未预设配置时，依次输入 **设备名 → 客户端令牌**。空输入会要求重新输入；设备 ID 自动生成，无需另填设备号。设备名、令牌和设备 ID 会保存到配置文件，后续启动不再重复询问。已有配置或环境变量提供的非空字段会直接使用，仅提示缺失项；空白设备名或令牌视为缺失。


```bash
remote-claude-client init --server wss://example.com/ws/client
remote-claude-client run
remote-claude-client config
remote-claude-client init --reset
```

`--server` 和 `--name` 显式更新所选配置文件；`init --reset` 清空名称和令牌后重新按顺序询问，保留设备 ID。`config` 只显示令牌是否已配置，不输出令牌本身。未指定子命令时等同 `run`。

客户端和服务器配置使用同目录临时文件、同步写入和原子替换；Unix 文件权限为 `0600`。读取损坏配置或保存失败会明确报错，不会静默覆盖已有凭据。客户端被拒绝注册时返回非零退出状态，可用 `init --reset` 重新配置。

Windows 下 `.cmd`、`.bat` 或无扩展名命令会通过 `cmd.exe /D /C` 启动。

## Web 前端

前端配置在构建时写入 bundle，无运行时配置文件。`VITE_BASE_URL` 用于部署路径前缀：

| 构建方式 | API 地址 | WebSocket 地址 |
|---|---|---|
| `pnpm dev` | `/api` | `/ws` |
| `VITE_BASE_URL=/remote_claude pnpm build` | `/remote_claude/api` | `/remote_claude/ws` |

从旧版纯环境变量配置迁移时，首次运行设置环境变量即可自动生成配置文件。
