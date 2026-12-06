# Security policy

## Reporting a vulnerability

Please report security problems privately through GitHub's
"Report a vulnerability" button on the repository's Security tab.
Do not open a public issue.

Include what you observed, how to reproduce it, and the version or commit.
You should get an acknowledgement within a week.

## Scope

In scope: anything that breaks a guarantee in
[docs/THREAT_MODEL.md](docs/THREAT_MODEL.md), for example

- recovering content or file names without the key,
- a modified video that decodes without an error,
- a crafted video or archive that crashes the decoder, exhausts memory or
  disk, or writes outside the output directory.

Out of scope: the items listed under "Out of scope" in the threat model.

## Supported versions

Until 1.0, only the latest release receives fixes.
