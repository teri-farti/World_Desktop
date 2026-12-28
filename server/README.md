# Blind signaling relay

![Docker](https://img.shields.io/badge/Docker-2496ED?style=flat&logo=docker&logoColor=white)
![Linux](https://img.shields.io/badge/Linux-333333?style=flat&logo=linux&logoColor=white)
![STUN / TURN](https://img.shields.io/badge/STUN%20%2F%20TURN-8A2BE2?style=flat)

## Linux Docker Compose

Use a dedicated Linux host with a public IPv4 address and DNS A record. Allow TCP 80/443 for Caddy, UDP and TCP 3478 for STUN/TURN and UDP 49160–49200 for allocations. Restrict access to trusted clients at the perimeter. Registration is open to anyone who can reach the endpoint, including issuance of TURN credentials. For NAT use a public/private mapping in WD_PUBLIC_IP and forward the same ports.

```sh
cd server
umask 077
cp .env.example .env
sed -i "s/^WD_TURN_SECRET=.*/WD_TURN_SECRET=$(openssl rand -hex 32)/" .env
# Set WD_DOMAIN and WD_PUBLIC_IP in .env before starting
docker compose config -q
docker compose up -d --build
docker compose ps
curl -fsS -X POST https://signal.example.org/v1/register | wc -c
```

Replace the example hostname. Expect 64 bytes. Compose derives both ICE URIs from WD_DOMAIN and overrides WD_BIND inside the private network. The standalone settings in .env.example are for direct binary deployments. Caddy manages HTTPS certificates in a named volume. TURN uses its own port without TLS. The relay has no data volume. Compose disables container logs, Caddy discards runtime logs and coturn uses an in-memory database with file logging redirected to /dev/null. Avoid dumping Compose configuration or process arguments, which can expose the shared secret. Host monitoring, DNS, providers and network infrastructure can still observe metadata. Use `docker compose down` to stop without deleting certificates.

## Native Linux service

For a standalone installation place the executable in /usr/local/bin/wd-signaling with mode 0755. Copy [wd-signaling.service](wd-signaling.service) into /etc/systemd/system and create /etc/world-desktop/signaling.env from .env.example with mode 0600 owned by root. Keep WD_BIND on loopback behind the TLS proxy and set the STUN and TURN URIs explicitly. Run `sudo systemctl daemon-reload` and `sudo systemctl enable --now wd-signaling`. Configure the reverse proxy and TURN separately for this deployment.

## Connect clients

Use the [bridge API](../docs/RUNTIME.md) on both clients with the same base URL `https://signal.example.org` without a path. Call `registerRoute(url: url)`, decode the JSON and exchange only the route values. Call `exchangeSignal` concurrently with routing ordered as [local route, local reader, remote route], the confirmed peer ID, a serialized Signal and opposite initiator flags. The UI has no server selector yet. TURN credentials do not enable automatic media relay in the current client.

Run `cargo run -p wd-signaling --locked` from the workspace. The process reads environment variables at startup. Set them in the service manager using [.env.example](.env.example) as a reference. It listens on 127.0.0.1:8080 by default. Terminate TLS at a controlled proxy for external clients. Suppress request bodies and capability headers in proxy logs, set request and connection limits, and restrict access to TURN issuance. The built-in relay uses short-lived in-memory queues. Restarting clears all routes.

| POST path | Request | Result |
| --- | --- | --- |
| /v1/register | Empty body | 32 route bytes followed by 32 secret reader bytes |
| /v1/send | Hex wd-route header and opaque binary body | 202 on enqueue |
| /v1/receive | Hex wd-route and wd-read headers | One envelope or an empty body |
| /v1/ice | Same headers as receive | Temporary coturn REST credentials and configured server URIs |

Share only the public route with the remote endpoint. The reader capability stays local. The default route lifetime is 60 seconds and the body limit is 65,536 bytes. Configure WD_STUN_URI, WD_TURN_URI and WD_TURN_SECRET (at least 32 bytes, shared only with coturn) for five-minute ICE credentials. Without that configuration, ICE issuance is unavailable. The endpoint authorizes by route ownership. Anyone able to register can obtain a route.

Clients exchange ephemeral handshake messages and authenticated encrypted signals. IP addresses, routes, sizes and timing remain visible. Arbitrary clients could submit arbitrary bytes. The server cannot validate that opaque payloads are correctly encrypted. It has no endpoint identity keys, persistent session history, audit upload API or media forwarding service. The optional SQL features do not persist routes or sessions.
