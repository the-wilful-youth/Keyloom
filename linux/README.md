# Keyloom for Linux

Next platform. Not started yet.

It has to read and write the same synced data as the macOS app: implement [docs/sync-format.md](../docs/sync-format.md) and check it against that page's test vectors before anything else.

Releases are tagged `linux-vX.Y.Z`, never plain `vX.Y.Z`: the macOS updater reads every `v` tag in this repository ([AGENTS.md](../AGENTS.md#repository-layout)). Don't mark a Linux release as GitHub's "latest release", because the README's Download button points there.
