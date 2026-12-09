# DBterm SQLx MySQL patch

Base: crates.io sqlx-mysql 0.8.6, copied from the installed Cargo registry.
Upstream MIT and Apache-2.0 licenses are retained in this directory.

Changed upstream files: connection/executor.rs, protocol/text/mod.rs,
protocol/text/query.rs.

- Expose `MySqlConnection::execute_raw_encoded(&[u8])` for SQL already encoded
  in the connection's `character_set_client`.
- Add an encoded COM_QUERY packet and an optional encoded body to the existing
  execution path. Ordinary query and prepared-statement execution are unchanged.
- Reuse authentication, TCP/SSH/TLS transport, packet framing, server error
  handling, result-set draining, and connection readiness tracking.
- Do not log encoded SQL as UTF-8. The caller must validate lossless encoding,
  set the matching session charset, and discard the session upon cancellation.

DBterm only uses this entry point for CREATE TRIGGER with validated session
context on a detached connection. Encoding preflight runs before the frontend
starts any DROP operation. The application tests include Latin-1 and GBK
roundtrips, unrepresentable characters, complete trigger bodies, and an isolated
loopback protocol peer which verifies exact COM_QUERY bytes, multiple OK results,
and server error propagation. No saved database is used by these tests.

On upgrades, rebase this small patch against the exact upstream source and rerun
the application context/loopback tests plus the protocol packet encoding test.
