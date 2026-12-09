#!/usr/bin/env python3
"""Real-Redis black-box tests. Uses only Python's standard library.

Starts an isolated temporary Redis and application processes. Never connects to,
flushes, or changes an existing Redis instance. Exit status is nonzero on failure.
"""

import argparse
import base64
from concurrent.futures import ThreadPoolExecutor
import http.client
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time
from urllib.parse import urlencode, urlsplit

from test_support import resolve_executable


def require(condition, message):
    if not condition:
        raise AssertionError(message)


def free_port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def redis_command(port, db, *parts):
    """Minimal RESP2 command client, deliberately isolated from application code."""
    with socket.create_connection(("127.0.0.1", port), timeout=3) as sock:
        stream = sock.makefile("rb")

        def read():
            line = stream.readline()
            if not line:
                raise RuntimeError("Redis closed connection")
            marker, value = line[:1], line[1:-2]
            if marker == b"+":
                return value.decode()
            if marker == b"-":
                raise RuntimeError(value.decode())
            if marker == b":":
                return int(value)
            if marker == b"$":
                length = int(value)
                if length < 0:
                    return None
                data = stream.read(length)
                require(stream.read(2) == b"\r\n", "Malformed RESP terminator")
                return data.decode()
            if marker == b"*":
                return [read() for _ in range(int(value))]
            raise RuntimeError("Unsupported RESP response: " + repr(line))

        def send(args):
            encoded = [str(p).encode() for p in args]
            packet = b"*%d\r\n" % len(encoded)
            for item in encoded:
                packet += b"$%d\r\n" % len(item) + item + b"\r\n"
            sock.sendall(packet)
            return read()

        send(("SELECT", db))
        return send(parts)


def request(base, path, method="GET", body=None, headers=None):
    target = urlsplit(base)
    conn_class = http.client.HTTPSConnection if target.scheme == "https" else http.client.HTTPConnection
    conn = conn_class(target.hostname, target.port, timeout=5)
    try:
        conn.request(method, path, body=body, headers=headers or {})
        response = conn.getresponse()
        return response.status, {k.lower(): v for k, v in response.getheaders()}, response.read()
    finally:
        conn.close()


def create(base, key, target, encoding="json", path="/short", headers=None):
    values = {"longUrl": target, "shortKey": key}
    actual_headers = dict(headers or {})
    if encoding == "json":
        body = json.dumps(values).encode()
        actual_headers["Content-Type"] = "application/json"
    elif encoding == "form":
        body = urlencode(values).encode()
        actual_headers["Content-Type"] = "application/x-www-form-urlencoded"
    elif encoding == "multipart":
        boundary = "linkvirel-smoke-boundary-2026"
        body = b""
        for name, value in values.items():
            body += (f"--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").encode()
        body += f"--{boundary}--\r\n".encode()
        actual_headers["Content-Type"] = "multipart/form-data; boundary=" + boundary
    else:
        raise ValueError(encoding)
    status, response_headers, data = request(base, path, "POST", body, actual_headers)
    try:
        result = json.loads(data)
    except ValueError:
        raise AssertionError(f"Creation did not return JSON: {status}, {data!r}") from None
    return status, response_headers, result


def success(result):
    return result.get("Code") == 1 and bool(result.get("ShortUrl"))


def wait_until(check, description, timeout=15):
    deadline = time.monotonic() + timeout
    last = None
    while time.monotonic() < deadline:
        try:
            if check():
                return
        except (OSError, http.client.HTTPException, RuntimeError) as error:
            last = error
        time.sleep(0.05)
    raise AssertionError(f"Timed out waiting for {description}: {last}")


class SubscriptionHandler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    requests_seen = []
    lock = threading.Lock()
    userinfo = "upload=1024; download=2048; total=1073741824; expire=1893456000"

    def do_HEAD(self):
        self.respond(False)

    def do_GET(self):
        self.respond(True)

    def respond(self, send_body):
        with self.lock:
            self.requests_seen.append((self.command, self.path, self.headers.get("User-Agent")))
        body = b"proxies: []\n"
        self.send_response(200)
        self.send_header("Subscription-Userinfo", self.userinfo)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        if send_body:
            self.wfile.write(body)

    def log_message(self, *_args):
        pass


def run(args):
    binary = str(Path(args.binary).resolve())
    redis_binary = str(resolve_executable(args.redis_server, description="redis-server"))
    require(Path(binary).is_file(), "Build the application first: " + binary)
    processes, logs = [], []
    subscription = ThreadingHTTPServer(("127.0.0.1", 0), SubscriptionHandler)
    thread = threading.Thread(target=subscription.serve_forever, daemon=True)
    thread.start()
    target = f"http://127.0.0.1:{subscription.server_port}/subscription?token=fixture"
    with tempfile.TemporaryDirectory(prefix="linkvirel-smoke-") as directory:
        temp = Path(directory)
        try:
            redis_port = free_port()
            redis_log = (temp / "redis.log").open("wb")
            logs.append(redis_log)
            processes.append(subprocess.Popen(
                [redis_binary, "--bind", "127.0.0.1", "--port", str(redis_port),
                 "--save", "", "--appendonly", "no", "--dir", directory],
                stdout=redis_log, stderr=subprocess.STDOUT))
            wait_until(lambda: redis_command(redis_port, 0, "PING") == "PONG", "temporary Redis")

            def start_app(name, db=7, status=None, cache=256, token=None, cors="*",
                          cors_enabled=True, dynamic=False, max_long_url_chars=None, env_file=False):
                port = free_port()
                base = f"http://127.0.0.1:{port}"
                # Poisoned host variables must not override JSON configuration.
                env = dict(os.environ)
                env.update({
                    "LINKVIREL_PORT": "1", "LINKVIREL_REDIS_DB": "15",
                    "LINKVIREL_REDIS_HOST": "127.0.0.1",
                    "LINKVIREL_REDIS_PORT": "1", "LINKVIREL_REDIS_PASSWORD": "ignored-host-password",
                    "LINKVIREL_CORS_ENABLED": "false", "UNRELATED_PORT": "1",
                    "LINKVIREL_MAX_LONG_URL_CHARS": "1",
                })
                config = {
                    "host": "127.0.0.1", "port": port,
                    "public_base_urls": [] if dynamic else [base],
                    "redis_host": "127.0.0.1", "redis_port": redis_port, "redis_password": "",
                    "redis_db": db, "redis_connections": 4,
                    "redis_timeout_ms": 1000, "redis_max_inflight": 256,
                    "cache_capacity": cache, "cache_ttl_secs": 60,
                    "negative_cache_ttl_ms": 100, "short_ttl_secs": 2,
                    "max_concurrent_requests": 1024, "request_timeout_secs": 5,
                    "cors_enabled": cors_enabled, "cors_origins": cors,
                    "api_token": token or "", "log_filter": "warn",
                }
                if status is not None:
                    config["redirect_status"] = status
                if max_long_url_chars is not None:
                    config["max_long_url_chars"] = max_long_url_chars
                if env_file:
                    config_path = temp / (name + ".env")
                    config_path.write_text("".join(
                        f"LINKVIREL_{key.upper()}='{value if isinstance(value, str) else json.dumps(value)}'\n"
                        for key, value in config.items()
                    ))
                    config_arg = "--env-file"
                else:
                    config_path = temp / (name + ".json")
                    config_path.write_text(json.dumps(config))
                    config_arg = "--config"
                log = (temp / (name + ".log")).open("wb")
                logs.append(log)
                process = subprocess.Popen([binary, config_arg, str(config_path)],
                                           env=env, cwd=directory,
                                           stdout=log, stderr=subprocess.STDOUT)
                processes.append(process)
                wait_until(lambda: process.poll() is None and request(base, "/api/readyz")[0] == 200, name)
                return base

            install = temp / "install"
            outside = temp / "outside-cwd"
            install.mkdir()
            outside.mkdir()
            copied_binary = install / ("Linkvirel.exe" if os.name == "nt" else "Linkvirel")
            shutil.copy2(binary, copied_binary)
            initialized = subprocess.run([str(copied_binary), "--init-config"], cwd=outside,
                                         capture_output=True, text=True, timeout=10)
            require(initialized.returncode == 0, "--init-config failed: " + initialized.stderr)
            generated = install / "Linkvirel.json"
            require(generated.is_file() and not (outside / "Linkvirel.json").exists(),
                    "default JSON must be next to executable, not cwd")
            defaults = json.loads(generated.read_text())
            require(defaults.get("port") == 28765 and defaults.get("redis_db") == 0
                    and defaults.get("cors_enabled") is True, "generated core defaults")
            if os.name != "nt":
                require(generated.stat().st_mode & 0o077 == 0, "generated config must have private permissions")
            original = generated.read_bytes()
            subprocess.run([str(copied_binary), "--init-config"], cwd=outside,
                           capture_output=True, timeout=10)
            require(generated.read_bytes() == original, "init overwrote an existing config")
            generated.write_text("{broken-json")
            invalid = subprocess.run([str(copied_binary), "--check-config"], cwd=outside,
                                     capture_output=True, timeout=10)
            require(invalid.returncode != 0 and generated.read_text() == "{broken-json",
                    "invalid default JSON was replaced or accepted")
            blank_json = temp / "blank-defaults.json"
            blank_json.write_text(json.dumps({"cors_enabled": "", "port": None, "redis_db": "",
                                              "public_base_urls": [], "redis_host": "127.0.0.1",
                                              "redis_port": redis_port, "redis_password": ""}))
            checked = subprocess.run([binary, "--config", str(blank_json), "--check-config"],
                                     cwd=outside, capture_output=True, timeout=10)
            require(checked.returncode == 0, "scalar blank defaults or empty URL array rejected")
            # Array fields accept []/null/absence, never JSON strings (even empty).
            for invalid_urls in ["", "https://v1.mk"]:
                invalid_array = temp / "invalid-array.json"
                invalid_array.write_text(json.dumps({"public_base_urls": invalid_urls}))
                rejected = subprocess.run([binary, "--config", str(invalid_array), "--check-config"],
                                          cwd=outside, capture_output=True, timeout=10)
                require(rejected.returncode != 0, "public_base_urls JSON string accepted")
            core_env = {
                "LINKVIREL_CORS_ENABLED": "", "LINKVIREL_PUBLIC_BASE_URLS": "[]",
                "LINKVIREL_REDIS_HOST": "127.0.0.1", "LINKVIREL_REDIS_PORT": str(redis_port),
                "LINKVIREL_REDIS_PASSWORD": "",
                "LINKVIREL_REDIS_DB": "", "LINKVIREL_PORT": "", "LINKVIREL_API_TOKEN": "",
            }
            for missing in [None, *core_env.keys()]:
                env_path = temp / "runtime.env"
                env_path.write_text("".join(f"{k}={v}\n" for k, v in core_env.items() if k != missing))
                before = env_path.read_bytes()
                check = subprocess.run([str(copied_binary), "--env-file", str(env_path), "--check-config"],
                                       cwd=outside, capture_output=True, timeout=10)
                require((check.returncode == 0) == (missing is None), "env required key validation: " + str(missing))
                require(env_path.read_bytes() == before, "env-file was unexpectedly modified")
                require(generated.read_text() == "{broken-json", "env mode wrote or read default JSON")
            missing_env = subprocess.run([str(copied_binary), "--env-file", str(temp / "missing.env"), "--check-config"],
                                         cwd=outside, capture_output=True, timeout=10)
            require(missing_env.returncode != 0 and not (temp / "missing.env").exists(), "missing env silently created")
            print("PASS executable-directory config, safe init, invalid-file preservation and required env-file keys", flush=True)

            app = start_app("app-302")
            peer = start_app("app-301", status=301)
            db0 = start_app("app-db0-no-cache", db=0, cache=0)
            require(request(app, "/api/healthz")[0] == 200, "healthz")
            require(request(app, "/")[0] == 200, "embedded homepage works outside repository")
            print("PASS startup, embedded assets and health/readiness", flush=True)

            # The runtime limit applies to input, including decoded Unicode, not existing redirects.
            larger = start_app("long-json", max_long_url_chars=32768)
            dotenv = start_app("long-dotenv", max_long_url_chars=9000, env_file=True)
            for base, max_chars in [(app, 8192), (larger, 32768), (dotenv, 9000)]:
                homepage = request(base, "/")[2]
                require(f'data-max-long-url-chars="{max_chars}"'.encode() in homepage,
                        "embedded UI did not receive the effective URL limit")
            prefix = "https://example.com/?q="
            long_target = prefix + "a" * (32768 - len(prefix))
            status, _, result = create(app, "limits-default", long_target, path="/api/short")
            require(status == 400 and result.get("Message") == "long URL exceeds 8192 characters",
                    "old config should still enforce 8192 characters")
            status, _, result = create(larger, "limits-custom", long_target, path="/api/short")
            require(status == 201 and success(result), "the configured limit must be inclusive")
            require(request(app, "/limits-custom", "HEAD")[1].get("location") == long_target,
                    "a lower creation limit must not break an existing redirect")
            status, _, result = create(larger, "limits-over", long_target + "a")
            require(status == 200 and result.get("Code") == 1001
                    and result.get("Message") == "long URL exceeds 32768 characters",
                    "legacy endpoint must enforce the same custom limit")
            unicode_target = prefix + "a" * (8999 - len(prefix)) + "😀"
            encoded = base64.b64encode(unicode_target.encode()).decode()
            status, _, result = create(dotenv, "limits-env", encoded, path="/api/short")
            require(status == 201 and success(result), ".env limit must count decoded Unicode code points")
            encoded = base64.b64encode((unicode_target + "😀").encode()).decode()
            status, _, result = create(dotenv, "limits-env-over", encoded, path="/api/short")
            require(status == 400 and result.get("Message") == "long URL exceeds 9000 characters",
                    ".env limit must reject decoded URLs above the bound")
            print("PASS configurable URL length in JSON/.env, Unicode/Base64 boundaries and UI", flush=True)

            # Existing Redis string keys retain their TTL and require no key migration.
            redis_command(redis_port, 7, "SET", "legacy", target, "PX", 10000)
            redis_command(redis_port, 7, "SET", "permanent", target)
            redis_command(redis_port, 7, "SET", "healthz", target)
            redis_command(redis_port, 7, "SET", "readyz", target)
            redis_command(redis_port, 0, "SET", "legacy", target + "&db=0")
            ttl_before = redis_command(redis_port, 7, "PTTL", "legacy")
            require(request(app, "/legacy")[1].get("location") == target, "raw legacy string key")
            require(request(db0, "/legacy")[1].get("location") == target + "&db=0", "DB isolation")
            ttl_after = redis_command(redis_port, 7, "PTTL", "legacy")
            require(0 < ttl_after <= ttl_before, "legacy TTL was extended or removed")
            require(request(app, "/permanent")[0] == 302, "permanent legacy mapping")
            require(redis_command(redis_port, 7, "PTTL", "permanent") == -1, "permanent TTL changed")
            for legacy_key in ["healthz", "readyz"]:
                for method in ["GET", "HEAD"]:
                    response = request(app, "/" + legacy_key, method)
                    require(response[0] == 302 and response[1].get("location") == target,
                            "health route shadows legacy key: " + legacy_key)
                    if method == "HEAD":
                        require(response[2] == b"", "legacy HEAD body")
            print("PASS DB isolation and original Redis key/value/TTL", flush=True)

            # First hop never contacts the target. UA must not change HEAD/GET semantics.
            before = len(SubscriptionHandler.requests_seen)
            for base, expected_status in [(app, 302), (peer, 301)]:
                for ua in ["curl/smoke", "Stash/5.0.0"]:
                    headers = {"User-Agent": ua}
                    get = request(base, "/legacy", headers=headers)
                    head = request(base, "/legacy", "HEAD", headers=headers)
                    require(get[0] == head[0] == expected_status, f"GET/HEAD status {expected_status}")
                    require(get[1].get("location") == head[1].get("location") == target, "GET/HEAD Location")
                    require(head[2] == b"", "HEAD body must be empty")
                    require("subscription-userinfo" not in head[1], "first hop proxies subscription header")
            require(len(SubscriptionHandler.requests_seen) == before, "shortener fetched target")
            location = request(app, "/legacy", "HEAD", headers={"User-Agent": "Stash/5.0.0"})[1]["location"]
            parsed = urlsplit(location)
            final = request(f"{parsed.scheme}://{parsed.netloc}", parsed.path + "?" + parsed.query,
                            "HEAD", headers={"User-Agent": "Stash/5.0.0"})
            require(final[0] == 200 and final[2] == b"", "followed HEAD did not reach final service")
            fields = dict(item.strip().split("=", 1) for item in final[1]["subscription-userinfo"].split(";"))
            require(set(fields) == {"upload", "download", "total", "expire"}, "subscription four fields")
            require(SubscriptionHandler.requests_seen[-1][0] == "HEAD", "follow HEAD changed method")
            require(SubscriptionHandler.requests_seen[-1][2] == "Stash/5.0.0", "follow HEAD lost User-Agent")
            print("PASS 301/302 GET/HEAD, Stash UA, no target proxy, final subscription four fields", flush=True)

            for encoding in ["json", "form", "multipart"]:
                for encoded in [False, True]:
                    key = encoding + ("-b64" if encoded else "-raw")
                    value = base64.b64encode(target.encode()).decode() if encoded else target
                    status, _, result = create(app, key, value, encoding)
                    require(status == 200 and success(result), f"create {encoding}/{encoded}: {status} {result}")
                    require(request(peer, "/" + key)[1].get("location") == target, "shared-instance resolution")
                    require(redis_command(redis_port, 7, "TYPE", key) == "string", "new mapping type")
                    require(redis_command(redis_port, 7, "GET", key) == target, "new mapping uses prefix/encoding")
                    require(0 < redis_command(redis_port, 7, "PTTL", key) <= 2000, "new mapping TTL")
            print("PASS JSON, URL-encoded, multipart, Base64 and cross-instance reads", flush=True)

            origin = {"Origin": "https://frontend.example"}
            preflight = request(app, "/short", "OPTIONS", headers={
                **origin, "Access-Control-Request-Method": "POST",
                "Access-Control-Request-Headers": "content-type, authorization"})
            require(preflight[0] in (200, 204), "CORS OPTIONS status")
            require(preflight[1].get("access-control-allow-origin") == "*", "CORS OPTIONS origin")
            require("POST" in preflight[1].get("access-control-allow-methods", "").upper(), "CORS OPTIONS methods")
            bad = create(app, "bad", "javascript:alert(1)", headers=origin)
            require(bad[0] == 200 and bad[2].get("Code") == 1001, "legacy business error format")
            require({"Code", "Message", "Data"}.issubset(bad[2]), "legacy error fields")
            require(bad[1].get("access-control-allow-origin") == "*", "CORS creation error")
            missing = request(app, "/not-present", headers=origin)
            require(missing[0] == 404 and missing[1].get("access-control-allow-origin") == "*", "CORS 404")
            modern = create(app, "bad-api", "javascript:alert(1)", path="/api/short", headers=origin)
            require(modern[0] == 400 and modern[2].get("Code") == 1001, "modern API semantic error status")
            print("PASS CORS preflight/errors and legacy/modern API error semantics", flush=True)

            # INFO observes actual Redis commands, independent of application counters.
            def evalsha_calls():
                info = redis_command(redis_port, 7, "INFO", "commandstats")
                for line in info.splitlines():
                    if line.startswith("cmdstat_evalsha:"):
                        return int(line.split("calls=", 1)[1].split(",", 1)[0])
                return 0

            redis_command(redis_port, 7, "SET", "cold-wave", target)
            before_calls = evalsha_calls()
            cold_barrier = threading.Barrier(32)

            def cold_read(_index):
                cold_barrier.wait(timeout=10)
                return request(app, "/cold-wave")[0]

            with ThreadPoolExecutor(max_workers=32) as pool:
                require(all(status == 302 for status in pool.map(cold_read, range(32))), "cold parallel resolve")
            require(evalsha_calls() - before_calls == 1, "one-key cold requests were not coalesced")
            print("PASS 32 concurrent cold reads issue one Redis EVALSHA", flush=True)

            secure = start_app("app-token-allowlist", token="smoke-secret", cors="https://frontend.example")
            unauthorized = create(secure, "secure", target, headers=origin)
            require(unauthorized[0] == 401, "optional token does not protect legacy creation")
            require(unauthorized[1].get("access-control-allow-origin") == origin["Origin"], "CORS auth error")
            allowed = create(secure, "secure", target, headers={**origin, "Authorization": "Bearer smoke-secret"})
            require(success(allowed[2]), "Bearer-authorized create")
            require(request(secure, "/secure")[0] == 302, "token unexpectedly protects resolution")
            wrong = create(secure, "secure-other", target, path="/api/short",
                           headers={"Authorization": "Bearer wrong"})
            require(wrong[0] == 401, "optional token does not protect modern API")
            denied = request(secure, "/api/healthz", headers={"Origin": "https://denied.example"})
            require("access-control-allow-origin" not in denied[1], "CORS allowlist accepts denied origin")
            print("PASS optional Bearer auth, public resolution and CORS allowlist", flush=True)

            barrier = threading.Barrier(32)

            def race(index):
                barrier.wait(timeout=10)
                return create(app if index % 2 else peer, "atomic-race", target)[2]

            with ThreadPoolExecutor(max_workers=32) as pool:
                results = list(pool.map(race, range(32)))
            require(sum(success(r) for r in results) == 1, "concurrent short-code creation must have exactly one winner")
            require(all(success(r) or r.get("Code") == 1001 for r in results), "unexpected race error")
            require(request(app, "/atomic-race")[0] == 302, "prime expiring positive cache")
            require(request(peer, "/atomic-race")[0] == 301, "prime peer expiring cache")
            time.sleep(2.2)
            require(request(app, "/atomic-race")[0] == 404, "positive cache extended Redis TTL")
            require(request(peer, "/atomic-race")[0] == 404, "peer cache extended Redis TTL")
            require(success(create(app, "atomic-race", target)[2]), "expired short code cannot be reclaimed")
            require(request(app, "/atomic-race")[0] == 302, "create must invalidate its local negative cache")
            print("PASS multi-instance atomic conflict, expiry, cache TTL and local miss invalidation", flush=True)

            # A disabled cache must observe external overwrite/deletion immediately.
            redis_command(redis_port, 0, "SET", "uncached", target)
            require(request(db0, "/uncached")[1].get("location") == target, "uncached resolve")
            redis_command(redis_port, 0, "SET", "uncached", target + "&changed=1")
            require(request(db0, "/uncached")[1].get("location") == target + "&changed=1", "disabled cache still served old URL")
            redis_command(redis_port, 0, "DEL", "uncached")
            require(request(db0, "/uncached")[0] == 404, "disabled cache ignored deletion")
            print("PASS disabled-cache live Redis reads", flush=True)

            dynamic = start_app("dynamic-cors-off", cors_enabled=False, dynamic=True)
            dynamic_result = create(dynamic, "dynamic", target, headers={
                "Host": "192.0.2.7:45678", "Origin": "https://frontend.example",
                "X-Forwarded-Proto": "https"})
            require(success(dynamic_result[2]), "dynamic public base create")
            require(dynamic_result[2]["ShortUrl"] == "http://192.0.2.7:45678/dynamic",
                    "dynamic short URL lost request Host or external port")
            require("access-control-allow-origin" not in dynamic_result[1], "cors_enabled=false ignored")
            off_preflight = request(dynamic, "/short", "OPTIONS", headers={
                "Origin": "https://frontend.example", "Access-Control-Request-Method": "POST"})
            require("access-control-allow-origin" not in off_preflight[1], "disabled CORS still permits preflight")
            print("PASS JSON-only configuration ignores host env; dynamic IP:port and disabled CORS", flush=True)

            print("All real-Redis black-box checks passed.", flush=True)
        except BaseException:
            for log in logs:
                log.flush()
                content = Path(log.name).read_text(errors="replace")
                if content:
                    print(f"--- {Path(log.name).name} ---\n{content[-4000:]}", file=sys.stderr)
            raise
        finally:
            for process in reversed(processes):
                if process.poll() is None:
                    process.terminate()
            for process in reversed(processes):
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait(timeout=2)
            for log in logs:
                log.close()
            subscription.shutdown()
            subscription.server_close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", default="target/debug/Linkvirel")
    parser.add_argument("--redis-server", default="redis-server")
    args = parser.parse_args()
    try:
        run(args)
    except (AssertionError, OSError, RuntimeError, http.client.HTTPException) as error:
        print("FAIL:", error, file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
