# Security policy

Beamer moves files between computers that don't trust each other, so security bugs matter here more than most.

## Reporting a vulnerability

Please **don't open a public issue**. Report it privately through GitHub: **Security → Report a vulnerability** on this repository. Include what an attacker controls (the ticket, the sender's file list, a relay, the network), what they get, and steps or a test that shows it.

You'll get a reply within a week. Fixes are released with credit to you, unless you'd rather not be named.

## In scope

- A sender making the receiver write outside the chosen folder, overwrite or delete files without being asked, or fill the disk past the free-space check.
- Data fetched before the receiver accepts, or over a relay when direct-only or the share's privacy mode forbids it.
- A Private or Anonymous share revealing an IP address it promises to hide.
- Anything that breaks the encryption or authentication of a transfer, or lets someone without the ticket get the files.

Bugs in [iroh](https://github.com/n0-computer/iroh), iroh-blobs or Tor itself should go to those projects. Tell us too if Beamer is affected.

## Supported versions

Beamer is pre-release. Only the latest commit on `main` gets fixes.
