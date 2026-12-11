# Setting up ntfy notifications

The shipped `ntfy` WASM plugin sends backup alerts (held runs, failed backups,
failed checks) to an [ntfy](https://ntfy.sh) topic.

1. Pick a private, unguessable topic URL (for example
   `https://ntfy.sh/sietch-<random>`) or point at your self-hosted ntfy server.
2. Enable the `ntfy` plugin and confirm its outbound `http` capability grant.
3. Configure the topic URL (and optional access token secret reference) and run
   a test notification.
