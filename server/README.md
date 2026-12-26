# Blind signaling relay

Run `cargo run -p wd-signaling --locked` from the workspace. The process reads environment variables at startup. Set them in the service manager using [.env.example](.env.example) as a reference. It listens on 127.0.0.1:8080 by default. Terminate TLS at a controlled proxy for external clients. Suppress request bodies and capability headers in proxy logs, set request and connection limits, and restrict access to TURN issuance. The built-in relay uses short-lived in-memory queues. Restarting clears all routes.

| POST path | Request | Result |
| --- | --- | --- |
| /v1/register | Empty body | 32 route bytes followed by 32 secret reader bytes |
| /v1/send | Hex wd-route header and opaque binary body | 202 on enqueue |
| /v1/receive | Hex wd-route and wd-read headers | One envelope or an empty body |
| /v1/ice | Same headers as receive | Temporary coturn REST credentials and configured server URIs |

Share only the public route with the remote endpoint. The reader capability stays local. The default route lifetime is 60 seconds and the body limit is 65,536 bytes. Configure WD_STUN_URI, WD_TURN_URI and WD_TURN_SECRET (at least 32 bytes, shared only with coturn) for five-minute ICE credentials. Without that configuration, ICE issuance is unavailable. The endpoint authorizes by route ownership. Anyone able to register can obtain a route.

Clients exchange ephemeral handshake messages and authenticated encrypted signals. IP addresses, routes, sizes and timing remain visible. Arbitrary clients could submit arbitrary bytes. The server cannot validate that opaque payloads are correctly encrypted. It has no endpoint identity keys, persistent session history, audit upload API or media forwarding service. The optional SQL features do not persist routes or sessions.
