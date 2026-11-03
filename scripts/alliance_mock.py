"""联盟标签查询接口的本地模拟服务，仅用于本地联调与回归测试。

规则：
  - 标签包含 "BZ" -> 仅 BZLM 侧返回 OK
  - 其他标签      -> 仅 G 盟侧返回 OK
这样可以在没有真实联盟接口的环境下跑通登记主链路。
"""

import json
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):  # noqa: N802
        tag = self.path.rsplit("/", 1)[-1].upper()
        is_bz = "BZ" in tag
        side = self.server.side
        ok_side = "bzlm" if is_bz else "g"
        if side == ok_side:
            body = {
                "name": f"模拟部落{tag[-4:]}",
                "state": "OK",
                "union": "BZLM" if side == "bzlm" else "G盟",
            }
        else:
            body = {"name": "", "state": "FALSE", "union": ""}
        raw = json.dumps(body, ensure_ascii=False).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(raw)))
        self.end_headers()
        self.wfile.write(raw)

    def log_message(self, *args):  # 静默
        pass


def main():
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 9010
    side = sys.argv[2] if len(sys.argv) > 2 else "g"
    server = ThreadingHTTPServer(("127.0.0.1", port), Handler)
    server.side = side
    print(f"mock alliance [{side}] on 127.0.0.1:{port}")
    server.serve_forever()


if __name__ == "__main__":
    main()
