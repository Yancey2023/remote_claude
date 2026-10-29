# 协议说明

所有消息均为 JSON。REST API 默认以 `/api` 为前缀，WebSocket 默认使用 `/ws`。

## REST API

| 方法 | 路径 | 鉴权 | 用途 |
|---|---|---|---|
| POST | `/api/auth/login` | 无 | 登录并返回 JWT |
| POST | `/api/auth/logout` | JWT | 登出 |
| POST | `/api/auth/verify` | JWT | 验证令牌 |
| POST | `/api/auth/change-password` | JWT | 修改密码 |
| GET/DELETE | `/api/devices`、`/api/devices/:id` | JWT | 查看或删除自己的设备 |
| POST/GET | `/api/sessions` | JWT | 创建或列出会话 |
| GET/DELETE | `/api/sessions/:id` | JWT | 查看或关闭会话 |
| POST/GET/DELETE | `/api/admin/users`、`/api/admin/users/:id` | Admin | 管理用户 |
| PATCH | `/api/admin/users/:id/status` | Admin | 启用或禁用用户 |
| POST | `/api/admin/users/:id/password` | Admin | 重置用户密码 |
| GET/DELETE | `/api/admin/devices`、`/api/admin/devices/:id` | Admin | 管理设备 |
| GET | `/api/admin/sessions`、`/api/admin/sessions/:id` | Admin | 查看全部会话和历史 |
| POST | `/api/admin/tokens` | Admin | 生成客户端令牌 |
| GET | `/api/downloads` | 无 | 列出客户端下载文件 |
| GET | `/api/downloads/sizes` | 无 | 获取客户端下载文件大小 |
| GET | `/api/downloads/{filename}` | 无 | 下载客户端文件 |

下载接口公开读取 `downloads_dir` 中的发布文件，供未登录的新设备通过命令行安装。仅支持目录内的单个普通文件，拒绝路径穿越、子目录和符号链接；此目录只应存放可公开分发的安装包。设备注册仍需客户端令牌，设备、会话和令牌管理接口仍需 JWT。

## WebSocket

### 设备通道 `/ws/client`

客户端先发送 `register`：`{ token, name, version, device_id }`。服务器回复 `registered`：`{ device_id }`。服务器发送 `ping`，客户端回复 `pong`。

业务消息包括：`command`、`terminal_input`、`terminal_resize`、`session_closed`、`list_directory`；客户端回复 `result_chunk`、`status_update` 和 `directory_list`。

### Web 通道 `/ws/web`

连接后首先发送 `{ type: "auth", payload: { token } }`。业务消息包括 `create_session`、`attach_session`、`command`、`terminal_input`、`terminal_resize`、`close_session` 和 `list_directory`；服务器回复 `session_created`、`result_chunk`、`device_status`、`directory_list` 或 `error`。

会话消息通常带有 `session_id`；目录请求使用 `request_id`，目录项格式为 `{ name, is_dir, size? }`。

## 协议版本 2

数据定义以 `package/protocol/src/lib.rs` 为准，执行 `cargo run -p remote-claude-protocol --bin export` 生成 `package/shared-types/src/generated.ts`；CI 用 `-- --check` 检查一致性。

- 设备 `register.payload` 增加可选 `protocol_version: 2`；`registered.payload.protocol_version` 表示服务端能力。缺少版本按 1 处理。
- 网页先发送 `auth`，收到 `auth_ok`（`connection_id`、`protocol_version`）后才能发业务请求。账号删除、停用、密码版本更新或 JWT 到期会关闭已有连接；每条命令和空闲校验均执行认证策略。
- `create_session.payload` 支持 `device_id`、`cwd`、`program` 和可选 `request_id`。同一用户重复请求 ID 返回原会话；已结束的请求 ID 不会创建新进程。`session_created` 和请求错误回传请求 ID。
- `result_chunk.payload` 保留 `session_id`、`chunk`、`done`，增加可选 `sequence`、`data_base64`、`replay`。序号从 1 开始且每个会话独立；服务端用 `result_ack`（`session_id`、`sequence`）确认，客户端在重连后重发未确认事件。结束状态与序号一起提交，重复事件不会再次广播。
- 设备注册并重发未确认事件后，发送 `session_snapshot`（`session_ids: string[]`）；服务端回复 `sync_sessions` 同样结构。客户端只对本次快照中服务端已不认可的会话执行回收，避免误杀快照之后创建的进程。
- 网页 `attach_session` 返回 `replay: true` 的历史片段和历史序号，随后发送 `session_attached`（`session_id`、`state`）。状态包含 starting/running/disconnected/exited/closed；网页仅在收到认证和附加确认后开放输入。
- 网页 `list_directory` 可带自己的 `request_id`。服务器生成内部请求 ID，只接受目标设备的响应，并把结果返回最初的连接与请求 ID。挂起请求最多 1024 个，30 秒过期。
- 下载清单 `GET /api/downloads` 和下载文件无需登录；清单只表示服务器上实际存在的文件。下载页只为可识别的平台二进制生成启动命令。

确认机制提供当前进程运行期间的有界重发与去重；完整终端历史没有写入数据库，跨服务器/客户端进程重启的恢复边界见 [实施记录](refactoring.md)。
