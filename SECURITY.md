# Security Policy

Scud is pre-release software, version 0.0.0. There is no release and no supported version, and nobody independent has audited it. Use it only on systems that you can throw away. Fixes go to `main`.

What the code relies on, and where that ends:

- **Changes of the host** need root and an approval of the exact plan. The package manager itself checks the signatures and makes the change. [How](docs/decisions/scud-nat-005.md)
- **Sources** count only after you approve their keys. Scud does not know which keys are the right ones. [How](docs/decisions/scud-cat-001.md)
- **Environments** run without root and get only the directories that you share. An environment is no virtual machine: its programs run on your kernel, as you, and with network access. [What they can reach](docs/decisions/scud-grant-001.md)

Controls that only the [architecture pages](docs/README.md) describe, such as signed policies, do not exist yet.

Do not disclose vulnerability details in a public issue or PR. If GitHub offers **Report a vulnerability** on the [Security page](https://github.com/Astraive/Scud/security), use it. If that option is unavailable, ask for a private reporting channel without sharing sensitive details publicly. Remove credentials and personal information from reports.
