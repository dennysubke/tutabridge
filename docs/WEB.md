# TutaBridge Web

A self-hosted IMAP and SMTP bridge for Tuta Mail

This community beta runs an unofficial, single-account server. Tuta runs its own service. The web edition has been tested with a synthetic mailbox. Real Tuta delivery, session resumption, Thunderbird and Apple Mail remain unverified. Use a disposable account for the [live checks](WEB-ACCEPTANCE.md) before relying on this build.

## Umbrel

Use the [community app](https://github.com/dennysubke/dennys-umbrel-app-store/tree/master/denny-tutabridge) and follow its certificate and setup guide. The Umbrel dashboard opens the browser console on HTTPS port 8986 to avoid the MeshChatX port. The standalone Docker defaults below are independent. IMAP and SMTP use the same ports on both installations.

## Use the published image

The public image for Linux AMD64 and ARM64 uses the same [source revision](https://github.com/dennysubke/tutabridge/tree/b25d721ff5eb2010adc810efa2e5de89f3d72966) as the [native checks](https://github.com/dennysubke/tutabridge/actions/runs/49161891883). No registry login is required. With Linux, Git, Docker Engine and Compose v2, start a new standalone project as follows.

```bash
git clone --branch web-server --single-branch https://github.com/dennysubke/tutabridge.git
cd tutabridge
git checkout --detach b25d721ff5eb2010adc810efa2e5de89f3d72966
export TB_IMAGE=ghcr.io/dennysubke/tutabridge-web:0.2.0-rc.5.web.1@sha256:29604b4d853a93d6e46a729cb61e505d53ff2a1add78b708c8e867a20524ac82
docker compose -f compose.web.yaml config --images
docker compose -f compose.web.yaml pull web
docker compose -f compose.web.yaml up -d --no-build
docker compose -f compose.web.yaml ps
```

Keep the same TB_IMAGE setting in the project's local .env file for subsequent Compose operations. Never put mailbox credentials or TOTP codes there. Continue with [network access](#network-access) and [certificate trust](#establish-trust-first). The server creates a separate administration password on first start.

| Linux architecture | Published manifest |
| --- | --- |
| AMD64 | `sha256:ee26f242e6efa6461b4c25fad5ac36f57742586a5a7ab7640296bee5616beeb5` |
| ARM64 | `sha256:c86284eaec293ebfddc4ffd1660eeab5910c763eddf7cccc0f72fb9fe9e43e85` |

## Build from source

Use Linux with Docker Engine and Compose v2, Git and Python 3.12. The Dockerfile builds the React bundle with Node 24.24.0 and the Linux server with Rust 1.95.0, CMake, NASM, pkg-config and libdbus headers. The runtime includes GnuPG, pass, OpenSSL, util-linux and tini. Use AMD64 or ARM64. Native builds take several minutes and more RAM than ordinary use.

```bash
git clone --branch web-server https://github.com/dennysubke/tutabridge.git
cd tutabridge
git submodule update --init --depth 1 tuta-repo
python3 scripts/sdk-prepare.py
docker compose -f compose.web.yaml config -q
docker compose -f compose.web.yaml up -d --build
docker compose -f compose.web.yaml ps
```

## Network access

By default all three ports bind only to 127.0.0.1. Use the same computer, or forward them over SSH from your workstation to the host. Verify its SSH host key first.

```bash
ssh -N -L 8985:127.0.0.1:8985 -L 19993:127.0.0.1:19993 -L 19465:127.0.0.1:19465 user@server
```

To use a private LAN instead, set the following values in a local Compose environment file before the first start. Replace the sample address and name. Make the name resolve to this address on every client. Restrict the published ports to trusted devices at the firewall. Avoid a wildcard bind and never forward them through a router.

```dotenv
TB_BIND=192.168.1.42
TB_HOST=bridge.home.arpa
TB_WEB_PORT=8985
TB_IMAP_PORT=19993
TB_SMTP_PORT=19465
```

Use a dedicated hostname with no untrusted services. Cookies are scoped to a host across ports. A dedicated host or SSH tunnel is preferable to sharing a hostname with applications you do not trust.

## Establish trust first

Run these commands at the trusted Docker host or through authenticated SSH. Keep the administration password out of terminal transcripts and screenshots.

```bash
docker compose -f compose.web.yaml cp web:/data/config/tutabridge/ca.pem tutabridge-ca.crt
openssl x509 -in tutabridge-ca.crt -noout -fingerprint -sha256
docker compose -f compose.web.yaml exec web cat /data/admin-password
```

Copy only the public CA certificate over a verified channel. Compare its SHA-256 fingerprint on the client with the server output. Import it as a trusted authority for TLS in the browser or operating system. For example, on macOS use Keychain Access, import into the login keychain, open the certificate and set its SSL trust. Firefox and Thunderbird may each need a separate import under Certificates → Authorities. Limit trust to the required profiles. Remove trust on decommissioning.

Open **https://localhost:8985** or the exact configured HTTPS name and port. Stop on any certificate warning. Never use an HTTP URL to sign in. The standalone Rust listener terminates TLS itself. The CA signs a one-year certificate for the selected hostname or IPv4 address. It has a five-year lifetime and name constraints. A local CA remains a sensitive signing authority. Keep its private key only on the protected volume and its encrypted backup. On startup the entrypoint renews a leaf with fewer than 30 days left. Arrange a controlled restart before expiry. Rotate the CA before its own expiry or if the hostname changes.

1. Enter the **administration password**. This password unlocks the console.
2. Open **Live**. Enter the Tuta email and **Tuta password**. If prompted, enter the current six-digit TOTP code. Security-key challenges are unsupported. The address and newly generated bridge password are committed only after success. A rejected login leaves the old account settings in place.
3. In **Connect**, check the host, ports and username. Choose **Show** to reveal the separate **bridge password** for both mail protocols. It hides after 30 seconds, on blur or when leaving the panel. Clipboard copies may outlive that interval. Stop the bridge before regenerating. Update both client passwords, then start the bridge again.
4. **Settings** controls the prefetch limit and strict reply threading while stopped. Zero preloads all mail. To reconnect, stop and start from Live. The service attempts one resume on container start for a configured account, even after a manual stop. A network interruption can trigger the core's event-stream reconnect. An expired session needs explicit reauthentication. Avoid rapid retries when Tuta is limiting requests.
5. **Sign out** ends administration only. Closing the page does not stop the mail service.

## Client configuration

Use the full account email for both usernames. IMAP and SMTP require the bridge password. TLS starts immediately when a socket opens. The web port carries neither mail protocol. Client menu paths are guidance, still pending hands-on validation.

| Connection | Default destination | Security |
| --- | --- | --- |
| Browser | localhost:8985 | HTTPS |
| Incoming IMAP | localhost:19993 → 1143 | SSL/TLS, normal password |
| Outgoing SMTP | localhost:19465 → 1025 | SSL/TLS, normal password |

**Thunderbird.** Import the verified mail CA first. Add an existing email account, choose [manual configuration](https://support.mozilla.org/en-US/kb/manual-account-configuration) and set both servers from Connect. Choose IMAP, SSL/TLS and normal password for each. Check the outgoing SMTP entry separately, including authentication and the complete username. Retest, save and check both receiving and sending. Do not select STARTTLS or accept a certificate exception.

**Apple Mail on macOS.** Import the verified mail CA in Keychain Access first. Add Other Mail Account, select IMAP and use the exact host from Connect for both servers. In Mail → Settings → Accounts → Server Settings, clear automatic management for incoming and outgoing connections. Enable TLS/SSL, enter both custom ports, use Password and fill the outgoing username and password too. Check the selected SMTP server in the server list. Some versions try standard ports during setup. If the wizard refuses manual configuration, keep the account pending and test on the target version before relying on it. Do not weaken certificate verification.

## Storage, recovery and update

The service runs as UID 10001 in standalone Compose. A named volume is initialized from /data in the image. For a bind mount, create an empty local Linux directory owned by the configured UID and GID with mode 0700. Do not share it between live instances. A nonblocking flock on /data/.lock also excludes the upstream CLI supervisor. The app drops Linux capabilities, has a read-only root and needs no desktop, Docker socket or privileged container.

- /data/config/tutabridge holds the configuration, local bridge password, TLS key pair, public CA and CA signing key, encrypted store, mail bodies and search data. The core chooses account-specific cache paths.
- /data/gnupg and /data/pass hold the passphrase-free key and encrypted Tuta session. /data/cache and /data/admin-password belong to the same security boundary. Umbrel supplies its own admin password.
- A full volume reader can recover the session and keys. The bridge decrypts mail on this server. Disk encryption alone cannot protect a running, compromised host. Use encrypted storage, trusted administrators and offline encrypted backups.
- **Backup** exports readable EML files with attachments to a private per-run directory under /data/exports and streams a ZIP over HTTPS to the initiating admin session. It reuses the active session. One job can run at a time. Leave space for the raw messages and the ZIP plus 256 MiB. An incomplete export fails closed. Failed jobs remove temporary data. Completed archives expire after 15 minutes and are removed on startup. A crash can leave plaintext until restart. Keep the downloaded file protected. A ZIP cannot restore the app.

For a consistent snapshot, finish exports, stop the app and back up the entire volume privately, preserving numeric ownership and modes. Preserve the compose settings and previous image identifier. Restore into an empty volume with the same UID and hostname while stopped. Start exactly one instance. Check the HTTPS fingerprint, saved session, folders and a sample search. A revoked Tuta session cannot be restored by copying files. Never delete the volume to fix a login issue.

For an update, stop the old container, snapshot, check out the reviewed revision, repeat submodule and SDK preparation and run Compose with `up -d --build --force-recreate` in the same project. Never add `-v` to `down`. If rollback is needed, stop the new container and restore the matching pre-upgrade snapshot and image together. For a hostname change move ca.key, ca.pem, key.pem, cert.pem and web-host from the configuration directory into protected offline storage while stopped. Restart with the new name, verify the new CA and replace trust on all clients. Use a fresh data volume for a different account. To migrate a CLI volume first clone it offline, remove its old localhost-only cert.pem and key.pem from the clone and confirm its pass path and internal ports match docker/config.toml.

## Implementation and maintenance

The Linux binary in crates/web uses tutabridge-core directly. The original Tauri frontend still builds with npm run build. The separate web entry and useWebBridge hook share Dashboard, ConnectionPanel, BackupPanel, the activity model and original CSS. Web settings expose only two typed fields. Desktop updater, tray, native paths, editable API base and MCP are absent. The web server rejects nonstandard core URL, bind address, authinfo, pass prefix, active MCP and changed internal ports.

The browser sends typed JSON requests. A server-side job owns each sign-in and its one-shot challenge. It times out after 180 seconds and does not hold a global bridge lock while waiting. A second session cannot submit or cancel it. SSE is one-way because the continuous traffic consists of status, activity and progress. Commands and downloads use HTTP. Fresh snapshots and a read-only fallback cover page reloads, missed events and buffering. No generic command forwarding is exposed.

The admin cookie is random, HttpOnly, Secure, SameSite Strict and host-only. Sessions expire after 30 idle minutes or eight hours total. Actions renew idle time. Passive streams do not. JSON actions require the configured HTTPS Origin and a session-bound CSRF header after login. The admin endpoint accepts eight attempts per minute and the account endpoint five across the instance. The UI avoids persistent browser storage. Inputs are cleared after use. This cannot guarantee physical memory erasure in the browser or SDK. Disable request-body logging in any intermediary. GET /healthz only describes the web process. Authenticated /api/status separately reports mailbox readiness.

The baseline is [v0.2.0-rc.5](https://github.com/spartanz51/tutabridge/commit/a947df6f5261095122fc0d608bb28eefd762ad31). [sdk/BASE](../sdk/BASE) pins official [373.261126.0](https://github.com/tutao/tutanota/commit/2fe299f2b00fb9a4ba2292f3f084d793b5d6d154). [sdk/EXPECTED](../sdk/EXPECTED) lists all 13 patch hashes, expected Git tree and content hash. The build guard remains in effect. The latest upstream main changes after the tag were AUR packaging only at review time. Upstream issue 77 reports confirmation of the uppercase address fix. Issue 145 was fixed in rc.4. Check 37 for the history of server minimum versions, 128 for the x86 baseline and 157 for first-login persistence.

For the next update, review the upstream release, SDK pin, model versions, login policy, cache schema, export semantics and listener lifecycle. Rebase the web changes on the new tag. Update the submodule and run scripts/sdk-prepare.py. Never edit generated SDK files or bypass the content guard. Update the lockfile intentionally. Verify all base image indexes, both native builds and the private disposable install before changing the store digest. Tuta can reject older clients with 474. Keep the session and update the bridge in that case.

For an image update, stop the project, take a complete offline snapshot and check out the matching source revision. Replace the TB_IMAGE pin in the local environment, pull the new image and run `docker compose -f compose.web.yaml up -d --no-build --force-recreate` from the same directory. Check the HTTPS identity, administration login and mailbox state before discarding the snapshot.

The [verification workflow](../.github/workflows/web.yml) publishes only on the maintainer's web-server branch when a push starts with the commit subject `Publish TutaBridge Web <version>`. Keep the version label, Compose default and package metadata in sync. The workflow loads the tested images, checks their labels and creates a multi-platform index. It refuses to overwrite an existing version. Before updating the store, verify anonymous access, compare the architecture manifests and configuration IDs to the builds, and require successful Umbrel installs from the pinned public index on both architectures.

The branch retains the upstream [GPL license](../LICENSE). Supply the exact corresponding source, SDK retrieval instructions and build files alongside any image. The test-only backend is compiled solely by cargo test. A live service must always use cargo build.
