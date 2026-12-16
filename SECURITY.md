# Security Policy

## Reporting a vulnerability

Please do not open a public issue. Report privately through
[GitHub Security Advisories](https://github.com/Snenjih/Labonair/security/advisories/new),
or write to info@snenjih.de.

Include the affected version or commit, steps to reproduce, and the impact you
expect. Never include real credentials, private keys or host data.

Labonair is maintained by one person. You can expect a first answer within a
week. Please allow time for a fix before disclosing.

## Supported versions

Only the latest release receives security fixes.

## Scope

Of particular interest: credential and secret handling, SSH host key
verification, the update mechanism, the MCP bridge and control socket, and
anything that lets terminal output or a remote server run code locally. The
intended boundaries are described in [docs/security.md](docs/security.md).
