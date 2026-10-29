# 部署指南

## Docker

根目录 Dockerfile 构建服务器镜像，并打包客户端发布产物到 `/app/downloads`。

```bash
docker build -t yanceyawa/remote-claude .
docker run -d --name remote-claude -p 8080:8080 \
  -e ADMIN_USER=admin \
  -e ADMIN_PASS=admin123 \
  -e JWT_SECRET=change-me \
  -v claude-config:/app/config \
  -v claude-data:/app/data \
  -v claude-downloads:/app/downloads \
  yanceyawa/remote-claude
```

生产环境请使用强密码和随机 JWT 密钥。配置、SQLite 数据库和下载目录都应使用持久化卷。镜像支持通过 Docker Hub 拉取：`docker pull yanceyawa/remote-claude`。

Compose 示例：

```yaml
services:
  remote-claude:
    image: yanceyawa/remote-claude
    ports:
      - "8080:8080"
    volumes:
      - claude-config:/app/config
      - claude-data:/app/data
      - claude-downloads:/app/downloads
    environment:
      ADMIN_USER: admin
      ADMIN_PASS: change-me
      JWT_SECRET: change-me
    restart: unless-stopped
volumes:
  claude-config:
  claude-data:
  claude-downloads:
```

## CI/CD

- `ci.yml`：push 到 main 或创建 Pull Request 时构建并测试 server、client、web。
- `docker.yml`：push 到 main 或 `v*` 标签时构建并推送 Docker 镜像，并执行部署流程。
- `release.yml`：由 cargo-dist 从 dist-workspace.toml 生成；PR 检查发布计划，版本标签构建五个平台客户端的归档、SHA-256 校验和、Shell/PowerShell 安装器并创建 GitHub Release。Web 资源仍由 deploy.yml 构建部署。

Docker 发布需要配置 `DOCKER_USERNAME`、`DOCKER_PASSWORD`；SSH 部署需要 `REMOTE_HOST`、`REMOTE_USER` 和 `ACCESS_TOKEN`。生产入口建议使用 nginx 终止 TLS，并代理 `/api/`、`/ws/client` 和 `/ws/web`。

## 客户端发布

采用 [cargo-dist 0.33.0](https://axodotdev.github.io/cargo-dist/book/) 管理安装归档和 GitHub 发布。固定配置位于根目录 `dist-workspace.toml`，只分发 client；server 和协议生成器不作为终端用户客户端安装。安装目标为 `~/.local/bin`，配置独立放在用户平台配置目录。

```bash
dist generate --check
dist plan
dist build --artifacts=local --target=x86_64-pc-windows-msvc
dist build --artifacts=global
```

修改配置后运行 `dist generate` 更新 release.yml。发布前提交代码并通过 CI，再推送对应版本标签。Release 使用已提交的 CHANGELOG.md，不再由发布流程向 main 自动提交变更。没有推送标签时，新的 GitHub 安装器尚无对应发布资产。

Docker 的自托管下载目录继续由现有五个平台原生构建提供原始二进制，沿用文件名以兼容下载命令。网页下载列表直接读取该目录，不依赖前端编译时版本号；公开下载不会读取浏览器 JWT。GitHub 安装器与自托管下载是两条分发通道，不会把私有仓库认证要求传入自托管安装命令。

服务器响应 SIGINT/SIGTERM，关闭升级连接并等待受跟踪任务，再关闭数据库。反向代理应覆盖来自客户端的转发 IP 头，后端保持在可信代理后方；登录和 WS 升级共用 IP 提取策略及 governor 限流。
