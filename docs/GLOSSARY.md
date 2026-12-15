# Glossary

- **Ticket** — the string a sender shares. An iroh `BlobTicket`: sender's endpoint address + root hash. Possessing it is permission to download.
- **Mode** — how a share trades speed for privacy: Fast (direct), Private (always through a relay, no IP in the ticket), Anonymous (through Tor). Chosen by the sender, read by the receiver from the ticket. ADR-0005.
- **Fingerprint** — short code derived from the sender's endpoint id, shown on both sides so two people can confirm they hold the same ticket.
- **Offer** — what the receiver sees before accepting: file list, total size, skipped symlinks, sender id. Built from the collection metadata only, no file data.
- **Collection** — the root blob listing every file (relative path → hash). One per send.
- **Path** — a network route of a connection: *direct* (IP, hole-punched) or *relay*. Not a filesystem path; say "file path" for those.
- **Path badge** — UI element showing the currently selected path, IP family and RTT.
- **Direct-only** — policy where file data only flows over a direct path; the relay is used for introduction only.
- **Partial store** — receiver's on-disk blob store at `<dest>/.beamer-partial/`, holding verified chunks until export.
- **Keep sharing** — sender serves the ticket to any number of receivers until closed (default is one-time).
