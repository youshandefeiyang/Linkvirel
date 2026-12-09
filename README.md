<p align="center">
  <img src=".github/assets/linkvirel.svg" width="144" height="144" alt="Linkvirel 图标">
</p>

<h1 align="center">Linkvirel</h1>

<p align="center">
  <img src="https://img.shields.io/badge/Linux-x86__64%20%2F%20ARM64%20%2F%20ARMv7-3976B4?style=flat-square&amp;logo=linux&amp;logoColor=white" alt="Linux x86_64、ARM64、ARMv7">
  <img src="https://img.shields.io/badge/Windows-x86__64-3976B4?style=flat-square" alt="Windows x86_64">
  <img src="https://img.shields.io/badge/macOS-Intel%20%2F%20Apple%20Silicon-3976B4?style=flat-square&amp;logo=apple&amp;logoColor=white" alt="macOS Intel、Apple Silicon">
  <a href="https://github.com/youshandefeiyang/Linkvirel/blob/HEAD/LICENSE"><img src="https://img.shields.io/badge/License-MIT-2A9461?style=flat-square" alt="MIT 许可证"></a>
</p>

[源码](https://github.com/youshandefeiyang/Linkvirel) · [部署](https://github.com/youshandefeiyang/Linkvirel#deployment) · [配置](https://github.com/youshandefeiyang/Linkvirel#configuration) · [API](https://github.com/youshandefeiyang/Linkvirel#api) · [下载](https://github.com/youshandefeiyang/Linkvirel/releases)

Linkvirel 是基于 Rust、Axum 和 Redis 的短链接服务：创建短链、内置 Web 页面、多个实例共享 Redis，并让 GET 与 HEAD 保持一致的重定向行为。

它只负责返回重定向，不代理或预取目标网站。订阅客户端跟随跳转后，从最终服务取得 `Subscription-Userinfo` 等响应头。

除可访问的 Redis 服务外，直接部署的运行文件只有 **Linkvirel 二进制和 Linkvirel.json**。HTML、CSS、JavaScript 和图标编译内嵌，字体使用系统字体、无需下载，不需要分发 `public/`、安装 Node/npm、构建前端或访问 CDN。源码仓库的 `public/` 是编译输入，不是运行附件。PM2 只是可选守护方式，不是应用依赖。

## 功能

- 支持自动短码与自定义短码，原子创建防止并发覆盖。
- JSON、URL 编码表单、multipart 和标准 Base64 输入，支持自定义长链接字符数上限。
- 网页生成成功后会尝试自动复制短链。移动端（包括 iOS Safari）请优先通过 HTTPS 访问；若浏览器未允许自动复制，仍可点击「复制」或长按短链手动复制。
- GET/HEAD 返回相同跳转状态和 `Location`；默认 302，可选 301、307、308。
- 多域名列表按当前 Host 选择 HTTPS 地址，同一短码可从多个配置域名访问。
- Redis 为唯一持久存储，主机、端口、密码分别配置，支持逻辑 DB 编号和多实例部署。
- 有界本地缓存、同 key 并发回源合并、Redis 连接复用和并发预算。
- 可开启或关闭 CORS，可选 Bearer 令牌保护创建接口。
- 二进制/PM2 使用 JSON；Docker 明确使用挂载的 `.env`，配置来源不会混用。

<a id="deployment"></a>

## 部署一：直接运行二进制

需要可访问的 Redis。Release 成功发布后，可从[下载页](https://github.com/youshandefeiyang/Linkvirel/releases)获取对应平台文件，重命名为 `Linkvirel`（Windows 为 `Linkvirel.exe`）。Linux 示例：

```bash
mv Linkvirel-linux-amd64-musl Linkvirel
chmod +x ./Linkvirel
./Linkvirel --init-config
# 编辑本目录 Linkvirel.json 中的 Redis 地址、端口等
./Linkvirel --check-config
./Linkvirel
```

默认配置是**二进制所在目录**的 `Linkvirel.json`，不依赖启动命令的当前目录。默认文件缺失时，首次启动会安全生成模板后读取；已有文件或错误文件不会被模板覆盖。`--init-config` 只生成后退出，`--check-config` 只校验后退出，不要求 Redis 在线。Unix 新生成配置权限为 `0600`。

显式指定另一个 JSON：

```bash
./Linkvirel --config /opt/linkvirel/config/Linkvirel.json --check-config
./Linkvirel --config /opt/linkvirel/config/Linkvirel.json
```

JSON 是二进制模式的唯一业务配置来源；宿主环境变量不会覆盖它，也不支持用 `--port` 等参数绕过 JSON。默认监听 `0.0.0.0:28765`。本机打开 `http://127.0.0.1:28765`，其他设备使用服务器实际 IP 和端口。

Windows 可直接运行：

```powershell
.\Linkvirel.exe --init-config
.\Linkvirel.exe --check-config
.\Linkvirel.exe
```

## 部署二：PM2 守护二进制

将对应平台的二进制、`Linkvirel.json`、[`ecosystem.config.cjs`](https://github.com/youshandefeiyang/Linkvirel/blob/HEAD/ecosystem.config.cjs) 放在同一个目录。二进制可以保留下载名称，例如 `Linkvirel-linux-arm64-musl` 或 `Linkvirel-linux-amd64-musl`，无需重命名。先确认文件有执行权限、直接启动与配置校验成功。

以下开机自启步骤适用于 Linux/macOS。先启动应用并生成系统启动配置：

```bash
pm2 start ecosystem.config.cjs
pm2 startup
```

如果 `pm2 startup` 输出了需要执行的 `sudo ...` 命令，按提示执行，完成开机启动服务注册。然后保存需要在开机时恢复的进程列表，再查看日志：

```bash
pm2 save
pm2 logs Linkvirel
```

使用同一系统用户管理和保存 PM2 进程列表。`pm2 logs` 会持续输出，按 `Ctrl+C` 退出日志查看，应用仍由 PM2 守护；后续调整进程列表后重新执行 `pm2 save`。

脚本按运行 PM2 的 Node.js 系统与架构选择对应的六平台产物名称，优先查找匹配的原始名称，再查找通用名 `Linkvirel`（Windows 为 `Linkvirel.exe`）。不会选取其他架构的文件；文件缺失或 Linux/macOS 未添加执行权限时，会给出明确错误。目录中同时存在原始名称和通用名称时，以当前平台的原始名称为准。

示例设置 `interpreter: 'none'`、`exec_mode: 'fork'` 和单实例；PM2 工作目录是二进制目录，配置参数使用绝对 JSON 路径，进程重启仍读取同一文件。`kill_timeout` 为 35 秒，给程序 30 秒的退出排空留出余量。

修改端口等业务配置应编辑 JSON 后 `pm2 restart Linkvirel`。不要给 Rust 程序使用 Node cluster 模式或 `-i max` 来共享监听端口。若需要多个 PM2 实例，为每个实例配置独立 JSON 与不同端口（如 28765、28766），共享同一 Redis DB 和 `public_base_urls` 域名列表，再通过 Nginx 统一入口。

### Nginx / 宝塔面板反向代理

直接运行二进制或使用 PM2 时，在宝塔站点配置的 `server { ... }` 内添加以下规则；已有 `location /` 时替换该段，避免重复定义。示例使用默认端口 `28765`，应与 `Linkvirel.json` 的 `port` 一致；修改应用端口后同步修改 `proxy_pass`。

```nginx
location ~* ^/(Linkvirel\.json|Linkvirel\.example\.json|ecosystem\.config\.cjs|LICENSE|README\.md)$ {
    return 404;
}

location / {
    proxy_pass http://127.0.0.1:28765;
    proxy_http_version 1.1;
    proxy_set_header Connection "";

    proxy_set_header Host $http_host;
    proxy_set_header X-Real-IP $remote_addr;
    proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
    proxy_set_header X-Forwarded-Host $http_host;
    proxy_set_header X-Forwarded-Proto $scheme;

    proxy_connect_timeout 5s;
    proxy_send_timeout 30s;
    proxy_read_timeout 30s;

    # 长链接跳转：适用于编码后约 32 KiB 的目标 URL。
    proxy_buffer_size 64k;
    proxy_buffers 4 32k;
    proxy_busy_buffers_size 64k;

    proxy_redirect off;
    proxy_cache off;
    proxy_intercept_errors off;
}
```

**删除站点中以下两段默认静态资源规则（如果存在）**，并检查 `extension/<站点域名>/*.conf` 等被包含的配置中是否也有同类规则：

```nginx
location ~ .*\.(gif|jpg|jpeg|png|bmp|swf)$
{
    expires      30d;
    error_log /dev/null;
    access_log /dev/null;
}

location ~ .*\.(js|css)?$
{
    expires      12h;
    error_log /dev/null;
    access_log /dev/null;
}
```

这些正则规则会优先于普通的 `location /` 匹配资源请求，转而读取网站目录；Linkvirel 的 JS、CSS 和图标由二进制内嵌提供，应交给后端返回，否则可能出现 `/app.js`、`/styles.css` 或图片 404。

HTTPS 站点还应在 `public_base_urls` 中配置实际的 HTTPS 域名，确保生成的短链使用正确协议。保存宝塔配置后检查并重载 Nginx：

```bash
/www/server/nginx/sbin/nginx -t &&
/www/server/nginx/sbin/nginx -s reload
```

#### 长链接的 Nginx 响应头缓冲区

创建短链成功，但访问时返回 `502`，且 Nginx 日志出现 `upstream sent too big header`，说明包含 `Location` 的上游响应头超过了 [`proxy_buffer_size`](https://nginx.org/en/docs/http/ngx_http_proxy_module.html#proxy_buffer_size)。默认值随平台而异，通常是 4 或 8 KiB。

上方完整反代示例已在 `location /` 内设置这三项缓冲区，适用于将 [长链接上限](#自定义长链接字符数上限) 调到 **32768 字符**、跳转目标编码后约 32 KiB 的场景。

- **独立 Nginx / 宝塔**：修改站点反代配置，执行 `nginx -t && nginx -s reload`（宝塔使用上面的可执行文件路径）。
- **Docker Compose**：将上方示例的三项缓冲区配置加入 [`scripts/nginx.conf.template`](scripts/nginx.conf.template) 的现有 `location /`。如果只改了模板，可在项目目录先验证新模板，再只重建 Nginx，不重建应用或 Redis：

  ```bash
  docker compose run --rm --no-deps nginx nginx -t &&
  docker compose up -d --no-deps --force-recreate nginx
  ```

  如果还修改了应用的 `.env`，需要重建应用容器才能让新上限生效，并保留原副本数。

缓冲区按**整个上游响应头的字节数**设置，不按 URL 字符数设置。中文、emoji 等做百分号编码后可能超过 64 KiB，需要按实际响应头大小调整以上三项。无需为此调大 `client_max_body_size`：Linkvirel 的创建请求体上限仍为 **256 KiB**；`large_client_header_buffers` 也不控制重定向的响应头。

可用一条接近实际最大长度的链接创建短链，再用 `curl -I https://s.example/abc123`（替换为生成的短链）检查第一跳。正常应收到配置的 3xx 状态和完整的 `Location`，无需跟随跳转。

## 部署三：Docker / Docker Compose

首次发布成功后，可直接拉取 [Docker Hub 成品镜像](https://hub.docker.com/r/youshandefeiyang/linkvirel) `youshandefeiyang/linkvirel:latest`，无需在本机编译。镜像支持 `linux/amd64`、`linux/arm64`、`linux/arm/v7`，Docker 会自动选择匹配当前主机的版本。

Docker 模式**必须准备完整 `.env` 文件**，不生成或读取 JSON；程序仅解析 `--env-file` 指定的文件，不回退宿主或容器进程环境。仅传 Docker 的 `--env-file` 参数不能代替挂载文件。

### Compose：单实例或三个实例

需要 Docker Compose **2.30+**，以支持必需的 raw env 文件配置。在项目目录运行以下命令，仓库只用于提供 Compose 文件、Nginx 配置和 `.env` 模板。

```bash
cp .env.example .env
# 编辑 .env；内置 Redis 使用 LINKVIREL_REDIS_HOST=redis、端口 6379，密码留空
docker compose pull
# 三个应用实例、Nginx 和持久化 Redis
docker compose up -d --scale app=3
curl -f http://127.0.0.1:28765/api/healthz
```

单实例使用 `docker compose up -d`。更新应用镜像时，先执行 `docker compose pull app`，再用相同的启动命令（保留原副本数）。应用不发布宿主端口，没有固定 `container_name`，所以扩容不会端口冲突。Nginx 用模板读取 `LINKVIREL_PORT`，空值采用 28765；代理保留原始 `Host` 和外部端口。Nginx 自身监听 28765；宿主映射由 `.env` 中的 `HTTP_PORT` 控制，默认同为 28765，它不属于应用业务配置。

如果长链接可以创建但无法跳转，见 [长链接的 Nginx 响应头缓冲区](#长链接的-nginx-响应头缓冲区) 中的模板配置与重建步骤。

Compose 要求 `.env` 存在，并把它只读绑定为 `/app/.env`，`create_host_path: false` 防止缺失文件变成目录。应用以 UID/GID `10001` 运行；挂载文件需要对该容器用户可读，请按部署环境安排权限，并勿提交真实凭据。Redis 开启 AOF，数据在 `redis-data` 命名卷；`docker compose down` 保留数据，`down -v` 会删除该卷。

### 已有 Redis，直接 Docker 运行

```bash
# 在尚无 .env 的部署目录下载模板；已有配置时跳过此行
curl -fsSL https://raw.githubusercontent.com/youshandefeiyang/Linkvirel/main/.env.example -o .env
# 编辑 .env：将 LINKVIREL_REDIS_HOST、LINKVIREL_REDIS_PORT、LINKVIREL_REDIS_PASSWORD 改成容器可访问的 Redis 连接信息
# 下面假设 .env 的 LINKVIREL_PORT=28765
docker pull youshandefeiyang/linkvirel:latest
docker run -d --name linkvirel --restart unless-stopped \
  --mount type=bind,src="$(pwd)/.env",dst=/app/.env,readonly \
  -p 28765:28765 youshandefeiyang/linkvirel:latest
```

挂载文件需能被容器的 UID/GID `10001` 读取。镜像入口固定为 `Linkvirel --env-file /app/.env`；没有挂载文件或缺少核心配置时明确失败，不会生成 JSON。镜像健康检查同样读取该文件，通过程序自身的 `--healthcheck` 检查本地 `/api/healthz`，兼容自定义监听端口；Redis 就绪状态另见 `/api/readyz`。

<a id="configuration"></a>

## 配置

[`Linkvirel.example.json`](https://github.com/youshandefeiyang/Linkvirel/blob/HEAD/Linkvirel.example.json) 是二进制/PM2 示例，[`.env.example`](https://github.com/youshandefeiyang/Linkvirel/blob/HEAD/.env.example) 是 Docker 示例。JSON 为扁平对象；普通字段缺失、`null` 或空字符串按默认值处理。`public_base_urls` 必须是数组，留空使用 `[]`（也接受缺失或 `null`），不能用空字符串代替。`redis_password` 的非空内容原样保留，包括空格。无效类型、非法值和未知业务字段会报错。

```json
{
  "cors_enabled": true,
  "public_base_urls": [],
  "host": "0.0.0.0",
  "port": 28765,
  "redis_host": "127.0.0.1",
  "redis_port": 6379,
  "redis_password": "",
  "redis_db": 0,
  "api_token": ""
}
```

| JSON 字段 | 默认值 | 含义 |
| --- | --- | --- |
| `cors_enabled` | `true` | CORS 总开关 |
| `public_base_urls` | `[]` | 按请求 Host 匹配域名；未匹配回退首项；空数组按访问 IP/Host 与端口生成 HTTP 短链 |
| `host` | `0.0.0.0` | HTTP 监听地址 |
| `port` | `28765` | HTTP 端口 |
| `redis_host` | `127.0.0.1` | Redis 主机或 IP，不含协议和端口 |
| `redis_port` | `6379` | Redis 端口，1–65535 |
| `redis_password` | 空 | 空时不发送 AUTH；非空时认证 Redis |
| `redis_username` | 空 | 可选 Redis ACL 用户名 |
| `redis_tls` | `false` | 可选 Redis TLS |
| `redis_db` | `0` | Redis 逻辑 DB 编号，显式选择，不是 Cluster hash slot |
| `api_token` | 空 | 可选创建接口 Bearer 令牌 |
| `redis_connections` | `8` | 每实例复用连接数 |
| `redis_timeout_ms` | `2000` | Redis 操作超时，毫秒 |
| `redis_max_inflight` | `4096` | Redis 操作并发上限 |
| `cache_capacity` | `100000` | 每实例缓存容量，`0` 关闭 |
| `cache_ttl_secs` | `30` | 正向缓存最长寿命，秒 |
| `negative_cache_ttl_ms` | `0` | 不存在短码的缓存时长，毫秒；默认关闭 |
| `short_ttl_secs` | `31536000` | 新短链 TTL，默认 365 天 |
| `max_long_url_chars` | `8192` | 创建短链时，原始 URL 的最大 Unicode 字符数；必须为正整数 |
| `redirect_status` | `302` | 301、302、307、308 之一 |
| `cors_origins` | `*` | 允许的 Origin，多个以逗号分隔，仅在 CORS 开启时生效 |
| `max_concurrent_requests` | `16384` | 每实例 HTTP 并发上限 |
| `request_timeout_secs` | `10` | HTTP 请求超时，秒 |
| `log_filter` | `warn,linkvirel=info` | 日志过滤规则，日志输出到标准输出/错误 |

### 自定义长链接字符数上限

不配置时默认为 **8192 个 Unicode 字符（按码点而非字节计数）**。例如要将上限提高到 32768：

- **二进制 / PM2**：在现有 `Linkvirel.json` 中添加或修改 `"max_long_url_chars": 32768`。重启程序；PM2 使用 `pm2 restart Linkvirel`。
- **Docker / Docker Compose**：在挂载到 `/app/.env` 的文件中添加或修改 `LINKVIREL_MAX_LONG_URL_CHARS=32768`，保留其他配置。用原有挂载参数重新创建容器；Compose 使用下文的重建命令，保留原副本数。

该设置只限制**新建**短链，不影响已有短链。多实例部署应使用相同的值，避免不同实例对同一个创建请求产生不同的校验结果。提高字符数上限不会扩大 **256 KiB** 的创建请求体限制（包含 JSON、表单或 Base64 等编码开销），也不会改变反代、浏览器、订阅客户端或目标服务自身的大小限制。

如果使用 Nginx 反代，建议同时检查 [长链接的 Nginx 响应头缓冲区](#长链接的-nginx-响应头缓冲区)。

### 多域名与动态 IP:端口

默认 `public_base_urls: []`，按访问请求中的 `Host` 生成 HTTP 短链，保留 IP/域名和外部端口，不根据 `X-Forwarded-Proto` 猜测 HTTPS。使用 HTTPS 域名时，将完整地址写入列表，例如：

```json
{
  "public_base_urls": ["https://v1.mk", "https://d1.mk"]
}
```

这里的两个域名仅为配置示例，不是默认值。请求 Host 匹配 `v1.mk` 时返回 `https://v1.mk/短码`，匹配 `d1.mk` 时返回 `https://d1.mk/短码`；未匹配时回退列表第一项。代理需传递原始 Host 和外部端口。

Redis key 不按域名分区，同一短码在两个域名下都能解析；创建时拒绝指向任意已配置域名的自指链接。修改域名列表不需要复制 Redis 数据。

可仅通过本地 Host 头模拟，无需访问示例域名或修改 DNS：

```bash
curl -sS http://127.0.0.1:28765/short \
  -H 'Host: v1.mk' -H 'Content-Type: application/json' \
  -d '{"longUrl":"https://example.com/target","shortKey":"alias-demo"}'
curl -I http://127.0.0.1:28765/alias-demo -H 'Host: d1.mk'
```

JSON 和 `.env` 都在启动时读取，修改后需要重启；二进制重新启动，PM2 使用 `pm2 restart Linkvirel`。Docker 修改 `.env` 后应重建 app 与 Nginx 容器，特别是 `LINKVIREL_PORT` 变化时，不能只执行 `docker compose restart`：

```bash
docker compose up -d --force-recreate --scale app=3 app nginx
```

单实例部署可将副本数改为 1。重建让应用重新读取挂载文件，也让 Nginx 的 `env_file` 与后端端口模板一起刷新。

### Docker `.env` 规则

以下八个键**必须出现**；不是只把它们设为宿主环境变量：

| 键 | 空值语义 |
| --- | --- |
| `LINKVIREL_CORS_ENABLED` | 默认 `true` |
| `LINKVIREL_PUBLIC_BASE_URLS` | 默认 `[]`，按请求 Host 生成 HTTP 短链 |
| `LINKVIREL_REDIS_HOST` | 不允许空值 |
| `LINKVIREL_REDIS_PORT` | 默认 `6379` |
| `LINKVIREL_REDIS_PASSWORD` | 不发送 AUTH |
| `LINKVIREL_REDIS_DB` | 默认 `0` |
| `LINKVIREL_PORT` | 默认 `28765` |
| `LINKVIREL_API_TOKEN` | 不启用创建认证 |

域名数组用单引号包裹 JSON，避免 dotenv 引号被误解：

```dotenv
LINKVIREL_PUBLIC_BASE_URLS='["https://v1.mk","https://d1.mk"]'
```

其他 JSON 字段对应 `LINKVIREL_` 加大写字段名，例如 `cache_capacity` 对应 `LINKVIREL_CACHE_CAPACITY`；`host` 对应 `LINKVIREL_HOST`。`LINKVIREL_MAX_LONG_URL_CHARS` 是可选键，省略时使用默认值 8192。高级配置见示例文件。日志通过 `log_filter` 配置。

`.env` 不进行宿主环境插值。密码等字面量含 `$` 时，使用单引号包裹，或把美元符号写成 `\$`；未转义的 `$` 会被拒绝。不要把真实 `.env` 或 JSON 凭据提交到仓库。容器中的 Nginx 使用 raw env 文件，仅为后端地址渲染端口，不把代理配置当作应用配置来源。

## Redis 兼容、多实例与缓存

新配置将 `redis_host`、`redis_port`、`redis_password` 分开填写；它们是客户端连接参数，不会自动修改外部 Redis 服务。空密码不会发送 AUTH。内置 Compose Redis 固定使用默认端口 6379 且未启用密码，因此默认密码留空；连接已有的有密码 Redis 时填写其真实端口和密码，服务端设置需在 Redis 端单独配置。`redis_username` 和 `redis_tls` 为可选字段。程序在内部安全构造连接 URL，密码无需手工做 URL 编码。

旧 JSON 的 `redis_url` 仅为兼容保留，不写入新模板；不能与新的 Redis 主机/端口/密码等连接字段混用，否则拒绝启动。

短码直接作为 Redis string key，value 为 URL，**不加前缀**。支持带 TTL 和永久映射，解析不会续期或重置 TTL。创建使用原子 `SET NX PX`，已有有效 key 不覆盖。

多个实例共享 Redis 与 DB；本版本面向单 Redis 端点，不实现 Cluster 分片路由。DB 编号不等于 Cluster 槽位；Redis Cluster 只支持 DB 0。

本地缓存每实例独立，寿命不超过映射剩余 TTL。外部直接删改 Redis 后，旧目标可能在正向缓存 TTL 内暂时可见；启用负向缓存时，外部新增也可能短暂返回 404。需要外部修改即时可见时关闭缓存，或在受控维护时重启全部实例。

<a id="api"></a>

## HTTP 与订阅客户端

| 路径 | 方法 | 行为 |
| --- | --- | --- |
| `/` | GET/HEAD | 内置 Web 页面 |
| `/api/short` | POST | 创建短链，推荐新客户端使用 |
| `/short` | POST | 旧版创建接口，保留 HTTP 200 兼容行为 |
| `/{shortKey}` | GET/HEAD | 解析短链并重定向 |
| `/api/healthz` | GET/HEAD | 进程存活；GET 成功返回 HTTP 200 和纯文本 `ok` |
| `/api/readyz` | GET/HEAD | 检查 Redis；GET 就绪时返回 HTTP 200 和纯文本 `ready`，不可用时返回 HTTP 503、`Code: 1002` |

### 创建短链：配置和使用 `api_token`

- **二进制 / PM2**：在现有 `Linkvirel.json` 中设置 `"api_token": "your-token"`。
- **Docker**：在挂载到 `/app/.env` 的文件中设置 `LINKVIREL_API_TOKEN=your-token`；即使不启用也要保留该键，此时值留空。

可用 `openssl rand -hex 32` 生成令牌。修改配置后重启进程或重新创建容器。留空时不校验令牌；启用后，仅 `POST /api/short` 和 `POST /short` 需要令牌，短链访问、存活与就绪检查均不需要。该令牌不是 Docker Hub 或 GitHub 的凭据。

推荐发送 `Authorization: Bearer <令牌>`，也支持 `X-API-Key: <令牌>`。两种头选其一；同时发送时，带 `Bearer ` 前缀的 `Authorization` 优先。不要把令牌放进 URL、查询参数或请求体。内置网页可在「访问凭证」中填入令牌。

```bash
API_TOKEN='your-token'  # 替换为服务端设置的同一个值
curl -i http://127.0.0.1:28765/api/short \
  -H "Authorization: Bearer ${API_TOKEN}" \
  -H 'Content-Type: application/json' \
  -d '{"longUrl":"https://example.com/subscription","shortKey":"demo"}'
```

未启用令牌时省略认证头。若改用 `X-API-Key`，将上例认证头替换为 `-H "X-API-Key: ${API_TOKEN}"`。

### 创建请求与响应

请求体支持 `application/json`、`application/x-www-form-urlencoded` 和 `multipart/form-data`，最大 256 KiB。表单字段与 JSON 字段同名；字段名区分大小写。

| 字段 | 说明 |
| --- | --- |
| `longUrl` | 必填字符串。可传原始 HTTP(S) URL，或该 URL 的 UTF-8 标准 Base64 编码（不是 URL-safe Base64）。按原始或解码后的整条 URL 计数，上限由 [`max_long_url_chars`](#自定义长链接字符数上限) 决定（默认 8192）；不可指向短链服务自身。 |
| `shortKey` | 可选字符串。省略或传 `""` 时自动生成 7 位字母数字短码。自定义短码区分大小写，允许 `A–Z`、`a–z`、`0–9`、`-`、`_`，长度 1–20；不能使用 `short`、`api`、`admin`，也不能覆盖现有短码。 |

创建成功示例（`/api/short` 为 HTTP 201，`/short` 为 HTTP 200）：

```json
{"Code":1,"ShortUrl":"http://127.0.0.1:28765/demo"}
```

错误响应包含 `Code`、`Message` 和固定为 `null` 的 `Data`。例如启用令牌后未发送令牌或令牌错误，两个接口都会返回 HTTP 401：

```json
{"Code":1002,"Message":"API token required","Data":null}
```

| 结果 | `/api/short` HTTP 状态 | `/short` HTTP 状态 | JSON `Code` |
| --- | --- | --- | --- |
| 创建成功 | 201 | 200 | `1` |
| 参数校验失败、必要的 Host 缺失或无效、请求体语法错误 | 400 | 200 | `1001` |
| 缺少 `Content-Type` 或媒体类型不受支持 | 415 | 200 | `1001` |
| 请求体可解析，但字段无法转换为所需类型（如 JSON 中 `longUrl` 为数字） | 422 | 200 | `1001` |
| 自定义短码已存在 | 409 | 200 | `1001` |
| 请求体超过 256 KiB | 413 | 413 | `1001` |
| 令牌缺失或无效 | 401 | 401 | `1002` |
| Redis 不可用、无法分配短码或服务并发已满 | 503 | 503 | `1002` |
| 请求超时 | 504 | 504 | `1002` |

**HTTP 状态与 JSON `Code` 是两个不同的值**。旧版 `/short` 返回 HTTP 200 不代表创建成功，客户端仍需确认 `Code == 1`，然后读取 `ShortUrl`。服务并发已满时的 503 带 `Retry-After: 1`；其他 503 不一定有该头。

### 解析短链与订阅客户端

`GET` 和 `HEAD` 成功时返回相同的重定向状态（默认 HTTP 302，可配置为 301、307 或 308）和 `Location`，不返回创建接口的 JSON。短码不存在或已过期时返回 HTTP 404；Redis 不可用时返回 503；已存 URL 无法作为 `Location` 时返回 502。这些应用错误在 GET 中返回 `Code: 1002`；HEAD 始终没有响应体。

CORS 开启后支持 OPTIONS 预检和应用错误响应。Stash UA 不改变跳转语义。第一跳不会携带来自远端的 `Subscription-Userinfo`；最终服务需支持 HEAD，客户端跟随到最终服务后读取 `upload/download/total/expire` 四字段。

```bash
curl -I http://127.0.0.1:28765/demo
curl -I -L --max-redirs 5 -A 'Stash/5.0.0' http://127.0.0.1:28765/demo
```

301/308 可能被客户端持久缓存；映射目标改变或复用过期短码时，客户端缓存与应用缓存互相独立。

## 构建与验证

`make release` 或 `bash scripts/build.sh` 在 Linux 默认选择本机架构的 musl target；需要对应 Rust target 和 musl 链接工具链。可用 `make release TARGET=aarch64-unknown-linux-musl` 显式指定目标，产物位于 `target/<target>/release/`，构建后自动校验二进制结构。开发与测试命令中的 `cargo build --release` 使用宿主工具链，不用于分发 Linux 可移植二进制。

Ubuntu Redis 可执行入口回归说明见 [CI 修复记录](https://github.com/youshandefeiyang/Linkvirel/blob/HEAD/docs/ci-executable-resolution.md)。

```bash
node --test scripts/test_clipboard.cjs
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-targets --locked
cargo build --release --locked
python3 scripts/config_smoke.py --binary target/release/Linkvirel
python3 scripts/smoke.py --binary target/release/Linkvirel --redis-server /path/to/redis-server
python3 scripts/embedded_smoke.py --binary target/release/Linkvirel --redis-server /path/to/redis-server
python3 scripts/redis_domains_smoke.py --binary target/release/Linkvirel --redis-server /path/to/redis-server
```

真实 Redis 黑盒脚本只用 Python 标准库，在临时目录启动 Redis、多个应用和最终订阅服务；不连接或清空已有 Redis。覆盖旧 key/TTL、DB 隔离、GET/HEAD、Stash、订阅四字段、表单/Base64、CORS、认证、原子冲突、过期、缓存和配置来源。`embedded_smoke.py` 另外验证独立目录仅二进制与 JSON 时的内嵌页面和资源，不依赖源码目录；`redis_domains_smoke.py` 验证真实 Redis 密码/无密码、多域名共享短码与全部 alias 自指拒绝，域名仅用本地 Host 头模拟，不访问示例站点。

轻量压测每线程复用一条 HTTP keep-alive 连接，输出 QPS、p50/p95/p99、状态分布和失败数；先测健康检查作为客户端/HTTP 基线，再测短链：

```bash
python3 scripts/benchmark.py --base-url http://127.0.0.1:28765 --path /api/healthz \
  --requests 20000 --concurrency 32 --expect-status 200
python3 scripts/benchmark.py --base-url http://127.0.0.1:28765 --path /demo \
  --requests 20000 --concurrency 32 --expect-status 302
```

Python 客户端、CPU、回环网络和容器转发都可能成为瓶颈，结果不是生产吞吐保证。

本轮配置、多域名、Redis 认证、独立双文件部署与实际构建记录见 [Linkvirel 本轮验收](https://github.com/youshandefeiyang/Linkvirel/blob/HEAD/docs/linkvirel-verification.md)。

<a id="releases"></a>

## GitHub Actions 与 Release

[发布入口](https://github.com/youshandefeiyang/Linkvirel/releases)与文档链接指向指定的项目仓库；工作流定义不表示已有成功发布的附件或镜像；下载与构建状态以 Release 和 Actions 的实际记录为准。实际验证范围见[本轮验收](https://github.com/youshandefeiyang/Linkvirel/blob/HEAD/docs/linkvirel-verification.md)。

`Rust CI` 执行格式、Clippy、单元测试、配置测试、真实 Redis 黑盒测试和独立二进制资源测试，并在 Linux amd64/arm64 原生构建。

`Build Release Binaries` 在 `main` 分支推送时自动构建六个平台，产物从对应 Actions 运行的 Artifacts 下载。只有 `v*` tag 推送或手动填写 `release_tag` 才发布 GitHub Release。已有 tag 会解析到其实际 commit，全部目标 checkout 同一 SHA；新 tag 使用手动选择的 revision，发布前再检查 tag 没有被移到其他 commit。所有六个目标成功、产物数量完整且每个 SHA256 校验通过后，才发布 Release。

| 固定产物名 | 实际运行目标 |
| --- | --- |
| `Linkvirel-linux-amd64-musl` | `x86_64-unknown-linux-musl` |
| `Linkvirel-linux-armv7-musl` | `armv7-unknown-linux-musleabihf`，ARMv7 hard-float |
| `Linkvirel-linux-arm64-musl` | `aarch64-unknown-linux-musl` |
| `Linkvirel-windows-amd64-musl.exe` | `x86_64-pc-windows-msvc`，静态 CRT |
| `Linkvirel-macos-amd64-musl` | `x86_64-apple-darwin` |
| `Linkvirel-macos-arm64-musl` | `aarch64-apple-darwin` |

三个 Linux 产物均显式使用 musl target 和静态 CRT；上传与发布前检查 ELF 架构，拒绝动态加载器和外部共享库依赖。测试用宿主二进制不作为下载产物上传。

每个二进制都有独立 `.sha256` 文件。`musl` 仅适用于三个 Linux ABI；Windows/macOS 的文件名按约定保留该后缀，并不使用 musl。六平台 workflow 的配置不等于所有平台已经在本地构建或运行验证，实际结果以对应 GitHub runner 为准。

`Docker Hub multi-architecture image` 构建 `linux/amd64`、`linux/arm64`、`linux/arm/v7` 并发布到 [Docker Hub](https://hub.docker.com/r/youshandefeiyang/linkvirel)。PR 只构建，不登录或发布；默认分支推送更新 `latest`，`v*` 标签推送发布同名镜像标签（例如 `:v1.0.0`），手动运行仅在勾选 `publish` 时发布所选分支或标签，不更新 `latest`。发布使用 Actions Secrets `DOCKERHUB_USERNAME` 和 `DOCKERHUB_TOKEN`，其账号须对 `youshandefeiyang/linkvirel` 有写权限。首次发布后，可用 `docker buildx imagetools inspect youshandefeiyang/linkvirel:latest` 查看实际支持的平台。

## 许可证

Linkvirel 采用 [MIT 许可证](https://github.com/youshandefeiyang/Linkvirel/blob/HEAD/LICENSE)，项目版权为 `Copyright (c) 2026 youshandefeiyang`。
