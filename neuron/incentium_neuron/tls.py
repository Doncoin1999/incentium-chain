"""Use the operating system's certificate check for HTTPS and wss:// connections.

Python normally checks server certificates against a list it loads itself. On
Windows that list can lack a root the system would fetch on demand (for example
Let's Encrypt's root on a computer that has never needed it), and it ignores
the way Windows and macOS are set up to trust antivirus HTTPS scanning, work
networks and company proxies. The browser then works while the node reports
SSLCertVerificationError.

`truststore` makes every ssl.SSLContext ask the operating system instead
(Windows CryptoAPI, macOS Security framework, the system store on Linux), so
the node trusts what the computer's browser trusts. If truststore is missing
nothing changes. Set INCENTIUM_SYSTEM_TRUST=0 to switch this off.
"""
from __future__ import annotations

import os
import ssl

_done = False


def use_system_trust() -> bool:
    """Ask the operating system to check certificates. True if it was switched on."""
    global _done
    if _done:
        return True
    if os.environ.get("INCENTIUM_SYSTEM_TRUST", "1").strip().lower() in ("0", "no", "off", "false"):
        return False
    try:
        import truststore  # type: ignore
    except Exception:
        return False
    try:
        truststore.inject_into_ssl()
    except Exception:
        return False
    _done = True
    return True


def is_cert_error(err: BaseException | None) -> bool:
    """True if the error (or one it wraps) is a failed certificate check."""
    seen = 0
    while err is not None and seen < 6:
        if isinstance(err, ssl.SSLCertVerificationError):
            return True
        text = f"{err.__class__.__name__} {err}"
        if "CERTIFICATE_VERIFY_FAILED" in text or "SSLCertVerificationError" in text:
            return True
        err = err.__cause__ or err.__context__
        seen += 1
    return False


CERT_HELP = (
    "This computer refused the secure connection to the Incentium network (certificate check failed). "
    "Common causes: antivirus software that scans HTTPS/encrypted connections, a work network or VPN, "
    "or a wrong date and time on this computer. Try another network (for example a phone hotspot), "
    "turn off HTTPS scanning or add rpc.incentium.org as an exception, and check the clock. Retrying."
)
