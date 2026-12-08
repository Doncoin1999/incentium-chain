import json
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

from substrateinterface import Keypair

from incentium_neuron.setup_miner import register


def test_invite_is_sent_on_its_own_and_202_is_returned(tmp_path):
    got = {}

    class H(BaseHTTPRequestHandler):
        def log_message(self, *a):
            pass

        def _send(self, code, obj):
            b = json.dumps(obj).encode()
            self.send_response(code)
            self.send_header("Content-Length", str(len(b)))
            self.end_headers()
            self.wfile.write(b)

        def do_GET(self):
            self._send(200, {"genesis": "0xabc", "invites": True})

        def do_POST(self):
            got.update(json.loads(self.rfile.read(int(self.headers["Content-Length"]))))
            self._send(202 if not got.get("invite") else 200, {"message": "waiting"})

    srv = ThreadingHTTPServer(("127.0.0.1", 0), H)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    key = tmp_path / "k.json"
    key.write_text(json.dumps({"secretPhrase": Keypair.generate_mnemonic()}))
    url = f"http://127.0.0.1:{srv.server_port}"
    code, _ = register(str(key), url, contact={"name": "A", "email": "a@x.org", "invite": "ICT-7K3M-Q9TD"})
    assert code == 200 and got["invite"] == "ICT-7K3M-Q9TD" and "invite" not in got["contact"]
    got.clear()
    code, _ = register(str(key), url, contact={"name": "A", "email": "a@x.org", "invite": ""})
    assert code == 202 and "invite" not in got
    srv.shutdown()
