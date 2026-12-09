import os
import ssl
import tempfile
import threading

from incentium_neuron import node as N
from incentium_neuron import tls


def test_is_cert_error_direct_and_wrapped():
    e = ssl.SSLCertVerificationError(1, "[SSL: CERTIFICATE_VERIFY_FAILED] certificate verify failed")
    assert tls.is_cert_error(e)
    try:
        try:
            raise e
        except ssl.SSLError as inner:
            raise ConnectionError("websocket failed") from inner
    except ConnectionError as outer:
        assert tls.is_cert_error(outer)
    assert tls.is_cert_error(Exception("SSL: CERTIFICATE_VERIFY_FAILED"))
    assert not tls.is_cert_error(ConnectionRefusedError("refused"))
    assert not tls.is_cert_error(None)


def test_system_trust_can_be_switched_off(monkeypatch):
    monkeypatch.setattr(tls, "_done", False)
    monkeypatch.setenv("INCENTIUM_SYSTEM_TRUST", "0")
    assert tls.use_system_trust() is False


def test_connect_explains_certificate_errors():
    home = tempfile.mkdtemp()
    cfg = N.Config(home)
    cfg.set(overrides={"rpc": "wss://rpc.example.test"})

    def refuse(url):
        raise ssl.SSLCertVerificationError(1, "[SSL: CERTIFICATE_VERIFY_FAILED] certificate verify failed")

    node = N.Node(cfg, chain_factory=refuse, register_fn=lambda c: (200, {}), detect=lambda h: None)
    t = threading.Thread(target=node.connect, daemon=True)
    t.start()
    for _ in range(50):
        if node.st.phase == "connecting":
            break
        threading.Event().wait(0.05)
    node.stop.set(); node.wake.set(); t.join(5)
    assert node.st.phase == "connecting"
    assert "antivirus" in node.st.message and "certificate" in node.st.message
