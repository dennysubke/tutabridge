# TutaBridge Web acceptance

Use the [web instructions](WEB.md) to build the service. Run the workflow named TutaBridge web verification in a disposable Linux environment. It uses no account secrets. Both native jobs build a Linux container, check the architecture, run tests/web-container.sh and install a package on an isolated umbrelOS host. Only that temporary host fixture is privileged. It should never run on an existing Umbrel. The browser job also runs the upstream scripts/check.sh.

For a separate browser run after SDK preparation on Linux with Rust 1.95, Node 24, libdbus headers, NASM, CMake, jq, OpenSSL and certutil installed, use a temporary home or test VM and a Python virtual environment.

```bash
npm --prefix ui ci
npm --prefix ui run build:web
cargo test --locked -p tutabridge-web
python3 -m pip install playwright==1.62.0 requests==2.32.5
python3 -m playwright install --with-deps chromium
test_server=$(cargo test --locked -p tutabridge-web --no-run --message-format=json | jq -r 'select(.executable != null) | .executable' | tail -1)
python3 tests/web.py "$test_server"
```

The test server binds loopback and uses synthetic sign-ins, mail events and messages. The test binary cannot validate Tuta access. Use only a normal container build for a real mailbox.

## Private live run

These checks remain open. Obtain explicit permission for a disposable Tuta account, its authenticator if applicable, and each Tuta and external recipient. Use only those recipients and synthetic messages. Never send anyone a credential, put one on the command line, record the browser or enable protocol debugging. Use a separate volume for each account. Record only revision, architecture, test ID, version, result and a redacted error category.

1. **Enrollment.** Start Compose on an empty test volume. Validate HTTPS and enter the admin password through the UI. Check that the web service is healthy with no mailbox. Enter the test account directly in Live. If the account uses TOTP, reload while waiting, open a second tab of the same session and complete the single challenge once. Confirm Connected. Repeat without TOTP only with a separately approved account. Do not remove a factor to run this test.
2. **TLS.** Copy the public mail CA through the trusted channel. Match the exact DNS name from Connect. From a client run the following in a terminal. Each connection must verify the chain and host and show the corresponding mail server greeting. For an IPv4 certificate replace -verify_hostname with -verify_ip. Do not proceed on any error.

```bash
host=localhost  # replace with the name shown in Connect
printf 'a LOGOUT\r\n' | openssl s_client -connect "$host:19993" -servername "$host" -verify_hostname "$host" -verify_return_error -CAfile tutabridge-ca.crt -quiet
printf 'QUIT\r\n' | openssl s_client -connect "$host:19465" -servername "$host" -verify_hostname "$host" -verify_return_error -CAfile tutabridge-ca.crt -quiet
```

3. **Clients.** Follow the manual settings in WEB.md for Thunderbird and Apple Mail independently. Verify authentication, the Live client list and a folder list. Close all browser tabs, keep the app running and verify the mail client stays usable.
4. **Delivery.** Create the known attachment below. Send a uniquely labelled message with it to each approved recipient. Verify Sent, absence of duplicates and delivery at the other end. Have each recipient reply with the attachment. Compare its SHA-256 after downloading it and compare text, non-ASCII subject and reply threading against Tuta's own interface. Check notifications and initial sync separately.

```bash
printf 'TutaBridge test attachment 01\n' > bridge-test.txt
openssl dgst -sha256 bridge-test.txt
```

5. **State.** In a test-only nested folder, move one labelled message, mark it unread and then read. Confirm the changes in Tuta and the other client. Save, reopen and edit a draft without sending it. Check search, refresh, trash and restoration on the test item. Compare folder counts. Do not empty folders.
6. **Reconnect.** Disconnect and restore the test network once. Check the warning, automatic event-stream recovery or manual Stop and Start. Verify that Stop ends existing IMAP connections. Regenerate the bridge password while stopped. Restart, confirm that clients need the new password and update both protocol entries.
7. **Restart and upgrade.** Save a private, encrypted offline snapshot of the stopped volume and the image ID. Restart it, then use the commands below to recreate it. Repeat with the next reviewed build, after SDK preparation, on this same project and volume. Verify that no Tuta password or factor is requested when the session is valid. Compare mail CA fingerprint, connection details, settings, test folder, attachment and indexed search after each run. A new web login is expected.

```bash
docker compose -f compose.web.yaml up -d --force-recreate --no-build
docker compose -f compose.web.yaml ps
# After preparing a reviewed update in this same checkout
docker compose -f compose.web.yaml up -d --force-recreate --build
```

8. **Export.** Include a message older than the preload limit. Count every test message per folder, including Spam and Trash. In Backup run one export. Observe progress, reload and download within 15 minutes. Compare counts and attachments with the source. Validate the downloaded ZIP without extracting or printing content. Substitute the actual file and total in the final two arguments.

```bash
python3 - mailbox.zip 12 <<'PY'
import email, email.policy, hashlib, pathlib, sys, zipfile
expected = hashlib.sha256(pathlib.Path("bridge-test.txt").read_bytes()).digest()
found = False
with zipfile.ZipFile(sys.argv[1]) as z:
    names = z.namelist()
    assert len(names) == len(set(names)) == int(sys.argv[2])
    assert z.testzip() is None
    for name in names:
        path = pathlib.PurePosixPath(name)
        assert not path.is_absolute() and ".." not in path.parts
        assert "\\" not in name and path.suffix == ".eml"
        m = email.message_from_bytes(z.read(name), policy=email.policy.default)
        assert m.keys()
        for part in m.walk():
            if part.get_filename() == "bridge-test.txt":
                assert hashlib.sha256(part.get_payload(decode=True)).digest() == expected
                found = True
assert found
print("Archive checks passed")
PY
```

9. **Expiration.** After 15 minutes verify that the download link disappears. Revoke only the test bridge session in Tuta. Confirm that the app asks for sign-in on rejection or next restart, remains healthy and preserves configuration. Reauthenticate and check the folder and search again.
10. **Cleanup.** Remove test trust and test data under the owner's retention policy. Record failures before proceeding. Keep real mailbox material and test secrets out of public issues, workflow logs and gallery images.
