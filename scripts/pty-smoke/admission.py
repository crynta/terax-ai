def check_gate(gate):
    """The stream scheme's refusals, measured in the real webview (multiplexed driver only)."""
    if gate is None:
        return
    foreign = gate["foreignOrigin"]
    expected = {
        "a valid request from the page succeeds": gate["positiveControl"] == 200,
        "a wrong token is 403": gate["wrongToken"] == [403],
        "an oversized body is 413": gate["oversized"] == 413,
        "a malformed body is 400": gate["malformed"] == 400,
        "a wrong method is 405": gate["wrongMethod"] == 405,
        "refusals from the page never reach the hub": gate["hubUntouchedByPageRefusals"],
        "a foreign origin holding a valid token gets no readable response": not foreign["anyReadable"],
        "a foreign origin never reaches the hub": foreign["hubUntouched"],
        "every foreign attempt was made": foreign["attempts"] == 10,
    }
    failed = [name for name, ok in expected.items() if not ok]
    if failed:
        raise RuntimeError(f"terax-pty admission checks failed: {failed}")
